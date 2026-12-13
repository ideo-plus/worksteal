//! 通知の保存先と実際の再送先を独立候補と比べる。
use super::*;

fn stored_target(w: &World, effect: &str) -> Option<String> {
  use rusqlite::OptionalExtension;
  w.raw()
    .query_row(
      "SELECT json_extract(payload_json,'$.target_bot') FROM outbox_entries
    WHERE effect_type=?1 AND (effect_type='InterruptWorker' OR idempotency_key LIKE 'dead-letter:%')",
      [effect],
      |r| r.get(0),
    )
    .optional()
    .unwrap()
    .flatten()
}

#[test]
fn issue43_itf_notification_targets() {
  let beta = RepoSpec::new("acme/beta", 1);
  let alpha = RepoSpec::new(ALPHA, 1);
  for file in ["pinnedTest_0", "missingTest_1", "operationsTest_2", "mutants/notice_test-lookupStep"] {
    let trace = states(&format!("{file}.itf.json"));
    let stored = trace[1]["n"]["stored"]["tag"].as_str().unwrap();
    let mut w = World::start(&[alpha, beta], false);
    let yaml = |w: &World, repos: &[RepoSpec]| {
      config_yaml(&w.db_path(), repos, false)
        .replacen("lieutenant_bot: lieutenant", "lieutenant_bot: OtherRepo", 1)
        .replace("lieutenant_bot: lieutenant", "lieutenant_bot: Original")
    };
    let config = yaml(&w, &[alpha, beta]);
    let config = if file.starts_with("operations") {
      config.replace("daemon:\n", "daemon:\n  operations_bot: Operations\n")
    } else {
      config
    };
    w.rewrite_config(&config);
    w.boot();
    let task = w.enqueue(beta.name, &[43]);
    w.timer(TimerInput::ScheduleRound);
    let worker = w.task_worker(beta.name, &task);
    let epoch = w.lease_epoch(beta.name, &task).unwrap();
    w.orca.fail_next_stop(PortError::new(PortErrorKind::Unavailable, "retry stop"));
    w.drive(RuntimeInput::Heartbeat(HeartbeatInput::WorkerSampled {
      repo: repo(beta.name),
      worker,
      epoch,
      status: OrcaStatusSample::Known(OrcaWorkerStatus::Errored),
      activity: WorktreeActivity::default(),
    }));
    if stored == "Missing" {
      let changed=w.raw().execute("UPDATE outbox_entries SET payload_json=json_remove(payload_json,'$.target_bot') WHERE effect_type='InterruptWorker'",[]).unwrap();
      assert_eq!(changed, 1);
      w.boot();
    }
    assert_eq!(stored_target(&w, "InterruptWorker").as_deref().unwrap_or("Missing"), stored);
    if trace.iter().any(|s| s["n"]["directory"]["tag"] == "OtherRepo") {
      w.rewrite_config(&yaml(&w, &[alpha]));
      assert!(matches!(
        w.drive(RuntimeInput::Config(ConfigInput::ReloadRequested)).replies.as_slice(),
        [ControlReply::Reloaded(..)]
      ));
    }
    if trace.iter().any(|s| s["n"]["directory"]["tag"] == "Replacement") {
      w.rewrite_config(&config.replace("Original", "Replacement"));
      assert!(matches!(
        w.drive(RuntimeInput::Config(ConfigInput::ReloadRequested)).replies.as_slice(),
        [ControlReply::Reloaded(..)]
      ));
    }
    w.orca.fail_next_stop(PortError::new(PortErrorKind::Rejected, "stop rejected"));
    w.advance(300);
    let stop = one(handle(&mut w, RuntimeInput::Timer(TimerInput::OutboxDue)));
    let stopped = execute(&mut w, stop);
    let mut requests = handle(&mut w, stopped);
    let target = stored_target(&w, "NotifyLieutenant");
    let correct = if stored == "Original" {
      "Original"
    } else if file.starts_with("operations") {
      "Operations"
    } else {
      "Missing"
    };
    assert_eq!(target.as_deref().unwrap_or("Missing"), correct);
    if target.is_none() {
      assert!(requests.is_empty());
      assert!(recover(&mut w).is_empty());
      assert_eq!(w.audit_count("InterruptTargetUnresolved"), 1);
      assert_eq!(trace.last().unwrap()["n"]["lastAttempt"]["tag"], "Missing");
      continue;
    }
    if file.starts_with("pinned") {
      w.notifier.fail_next(PortError::new(PortErrorKind::Unavailable, "retry notification"));
      let request = one(requests);
      let PortRequest::Deliver { payload, .. } = &request else { panic!("notice delivery") };
      let OutboxPayload::Notice(message) = payload.as_ref() else { panic!("notice payload") };
      let first_attempt = trace.iter().find(|state| state["n"]["lastAttempt"]["tag"] != "Missing").unwrap();
      assert_eq!(message.target_bot, first_attempt["n"]["lastAttempt"]["tag"].as_str().unwrap());
      let failed = execute(&mut w, request);
      handle(&mut w, failed);
      assert_eq!(stored_target(&w, "NotifyLieutenant"), target);
      w.advance(300);
    }
    requests = recover(&mut w);
    let delivered = execute(&mut w, one(requests));
    handle(&mut w, delivered);
    let notice_status: String = w
      .raw()
      .query_row("SELECT status FROM outbox_entries WHERE effect_type='NotifyLieutenant'", [], |row| row.get(0))
      .unwrap();
    assert_eq!(notice_status, "delivered", "NotifyLieutenant outbox row must be marked delivered");
    let notified: Vec<_> = w
      .notifier
      .delivered()
      .iter()
      .filter(|m| matches!(m.body, LieutenantNotice::DeliveryAbandoned { .. }))
      .map(|m| m.target_bot.as_str())
      .collect();
    assert_eq!(notified, [correct]);
    let last = &trace.last().unwrap()["n"];
    assert_eq!(last["lastAttempt"]["tag"] == correct, !file.starts_with("mutants/"));
  }
}
