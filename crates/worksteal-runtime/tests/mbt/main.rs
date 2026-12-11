//! Quint 0.35.0 の ITF コーパスを、実物の `RuntimeCore`＋`SyncDriver`＋決定論フェイク＋一時 SQLite に再生する MBT。
//!
//! コーパスは `scripts/gen_mbt_corpus.py` が生成してコミットしたもの（`verification/quint/traces/`）を読むので、
//! この試験は Quint なしで動く。対応の詳細は `action_driver.rs`・`projection.rs`・`undecidable.rs` を参照。

mod action_call;
mod action_decoder;
mod action_driver;
mod applied;
mod assignment_driver;
mod corpus;
mod coverage;
mod github_driver;
mod harness_mirror;
mod harness_world;
mod itf_state;
mod itf_trace;
mod itf_value;
mod key_map;
mod observation_kind;
mod projection;
mod quint_github;
mod quint_metrics;
mod quint_repo;
mod quint_state;
mod quint_tags;
mod quint_task;
mod quint_worker;
mod quint_worktree;
mod step_args;
mod step_record;
mod trace_replay;
mod undecidable;
mod verdict;

use action_call::ActionCall;
use corpus::Corpus;
use coverage::Coverage;
use observation_kind::ObservationKind;
use step_record::StepRecord;
use trace_replay::TraceReplay;
use undecidable::Undecidable;
use verdict::Verdict;
use worksteal_domain::{PriorityTier, TaskState};
use worksteal_runtime::ControlReply;

const MAIN_TRACES: usize = 47;
const RANDOM_TRACES: usize = 20;
/// 主コーパスの `.fail()` 11 ステップの内訳：Rust も拒否する（状態不変で、応答は `Rejected` か割当なし）9 件と、
/// 構造上写せない名前付きの 2 件。
const REJECTED_FAIL_STEPS: usize = 9;
const DRY_RUN_ASSIGN: &str = "sc026DryRunAssignFailTest#2";
const STEAL_WRONG_OLD_WORKER: &str = "stealWrongOldWorkerFailTest#5";
/// 主コーパスに 1 回しか現れない action（Q-3c-3）。
const SINGLE_SHOT: [&str; 5] =
  ["promoteStalePr", "heartbeatObserveIdle", "dryRunEvaluate", "daemonRestart", "checkIssueCloseGrace"];

fn replay_all(corpora: &[Corpus]) -> Vec<StepRecord> {
  corpora
    .iter()
    .flat_map(|corpus| TraceReplay::run(&corpus.name, &corpus.steps, &corpus.states).unwrap_or_else(|e| panic!("{e}")))
    .collect()
}

fn coverage_of(records: &[StepRecord]) -> Coverage {
  let mut coverage = Coverage::default();
  coverage.add(records);
  coverage
}

#[test]
fn main_corpus_replays_without_mismatch() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(corpora.len(), MAIN_TRACES);
  let records = replay_all(&corpora);
  let coverage = coverage_of(&records);
  eprintln!("main corpus\n{}", coverage.report());
  assert!(coverage.mismatches().is_empty(), "mismatches:\n{}", coverage.mismatches().join("\n"));
  let failing: Vec<&StepRecord> = records.iter().filter(|r| r.expect_fail).collect();
  assert_eq!(failing.len(), REJECTED_FAIL_STEPS + 2, "the .fail() steps of the main corpus");
  let mut rejected = 0;
  for record in failing {
    match record.at.as_str() {
      // dry-run 中の割当は読み取り専用の計画に替えるので、状態が変わらないのは構造上当然（拒否の一致ではない）。
      | DRY_RUN_ASSIGN => assert!(
        record.verdict == Verdict::Match && record.replies.iter().all(|r| matches!(r, ControlReply::Planned(_))),
        "{DRY_RUN_ASSIGN}: {:?} {:?}",
        record.verdict,
        record.replies
      ),
      // Rust の割当の入力には旧担当の指定がない。
      | STEAL_WRONG_OLD_WORKER => assert_eq!(
        record.verdict,
        Verdict::Undecidable(Undecidable::OldWorkerNotAnInput),
        "{STEAL_WRONG_OLD_WORKER}"
      ),
      | at => {
        let refused = record.inputs > 0
          && record.launches == 0
          && (record.replies.iter().any(|r| matches!(r, ControlReply::Rejected(_)))
            || record.replies.iter().all(|r| *r == ControlReply::Accepted));
        assert!(
          record.verdict == Verdict::Match && refused,
          "{at}: .fail() step was not rejected: {:?} {:?} launches {}",
          record.verdict,
          record.replies,
          record.launches
        );
        rejected += 1;
      },
    }
  }
  assert_eq!(rejected, REJECTED_FAIL_STEPS, "9 rejections + {DRY_RUN_ASSIGN} + {STEAL_WRONG_OLD_WORKER}");
  for action in SINGLE_SHOT {
    assert!(coverage.decidable_of(action) >= 1, "{action} is not decidably replayed in the main corpus");
  }
}

#[test]
fn random_corpus_replays_without_mismatch() {
  let corpora = Corpus::random().unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(corpora.len(), RANDOM_TRACES);
  let coverage = coverage_of(&replay_all(&corpora));
  eprintln!("random corpus\n{}", coverage.report());
  assert!(coverage.mismatches().is_empty(), "mismatches:\n{}", coverage.mismatches().join("\n"));
}

#[test]
fn every_action_is_decidably_replayed() {
  let mut records = replay_all(&Corpus::main().unwrap_or_else(|e| panic!("{e}")));
  records.extend(replay_all(&Corpus::random().unwrap_or_else(|e| panic!("{e}"))));
  let coverage = coverage_of(&records);
  eprintln!("main + random corpus\n{}", coverage.report());
  assert!(coverage.undecided_actions().is_empty(), "never decidably replayed: {:?}", coverage.undecided_actions());
  let (numerator, denominator) = coverage.undecidable_ratio();
  assert!(denominator > 0);
  assert!(numerator * 5 < denominator, "undecidable rate {numerator}/{denominator} is not below 20%");
}

/// ステップ表と ITF の食い違い（状態数・`.fail()` の位置）は、再生の前にエラーにする（REV38-012）。
#[test]
fn a_step_table_out_of_line_with_the_trace_is_rejected() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc026DryRunAssignFailTest").expect("sc026");
  let short = &corpus.states[..corpus.states.len() - 1];
  assert!(TraceReplay::run(&corpus.name, &corpus.steps, short).is_err(), "states != steps + 1");
  let mut steps = corpus.steps.clone();
  steps[2].1 = false;
  assert!(TraceReplay::run(&corpus.name, &steps, &corpus.states).is_err(), "a disabled state without .fail()");
  steps[2].1 = true;
  steps[1].1 = true;
  assert!(TraceReplay::run(&corpus.name, &steps, &corpus.states).is_err(), ".fail() with an enabled state");
}

/// ネガティブ対照：期待（Quint の次状態）を 1 か所壊すと、射影の比較が不一致を返す。
#[test]
fn a_corrupted_expectation_is_reported_as_a_mismatch() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc001NormalFlowTest").expect("sc001");
  let mut states = corpus.states.clone();
  let assigned = states[3].as_mut().and_then(|s| s.tasks.get_mut(&2)).expect("task 2 after the first assignment");
  assigned.state = TaskState::Queued;
  let records = TraceReplay::run(&corpus.name, &corpus.steps, &states).expect("replay");
  assert!(matches!(records[2].verdict, Verdict::Mismatch(_)), "got {:?}", records[2].verdict);

  let mut states = corpus.states.clone();
  states[3].as_mut().expect("state").metrics.stale_epoch_rejections += 1;
  let records = TraceReplay::run(&corpus.name, &corpus.steps, &states).expect("replay");
  assert!(matches!(&records[2].verdict, Verdict::Mismatch(d) if d.contains("counter")), "got {:?}", records[2].verdict);
}

/// ネガティブ対照（REV38-001）：Quint で一度も回復 tier を持たなかったタスクを Rust が回復 tier にしたら、D8 で
/// 比較から外さずに不一致にする。`sc004` の Quint 側から `StalePrRecovery` を消すと、#11 の実際の `StalePrSweep`
/// で Rust だけが回復 tier になる。
#[test]
fn a_recovery_tier_quint_never_had_is_reported_as_a_mismatch() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc004FourTierPriorityTest").expect("sc004");
  let mut states = corpus.states.clone();
  for task in states.iter_mut().flatten().flat_map(|s| s.tasks.values_mut()) {
    if task.recovery_tier == Some(PriorityTier::StalePrRecovery) {
      task.recovery_tier = None;
    }
  }
  let records = TraceReplay::run(&corpus.name, &corpus.steps, &states).expect("replay");
  assert_eq!(records[11].action, "promoteStalePr");
  assert!(
    matches!(&records[11].verdict, Verdict::Mismatch(d) if d.contains("StalePrRecovery")),
    "got {:?}",
    records[11].verdict
  );
}

/// 順序逆転の対照（REV38-002）：`sc031And032` の #7 を「`obs_seq` が古い（2 ≤ 2）`ObsPrDroppedFromMq` の Webhook」に
/// 差し替えた派生トレース。Quint は `staleSeq` で捨てる（前後の状態が同じなので次状態はそのまま使える）。ハーネスは
/// 過去の `updated_at` で実際に送り、Rust も脱落を適用しないことを確かめる。
#[test]
fn a_stale_sequence_webhook_is_sent_and_ignored() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc031And032TwoStageObservationTest").expect("sc031");
  let mut steps = corpus.steps.clone();
  assert_eq!(corpus.states[7], corpus.states[8], "#7 is ignored by Quint");
  steps[7].0 = ActionCall::ObserveGitHub {
    key: 1,
    kind: Some(ObservationKind::DroppedFromMq),
    seq: 2,
    obs_time: 100,
    wh_id: 102,
    is_poll: false,
  };
  let records = TraceReplay::run(&corpus.name, &steps, &corpus.states).expect("replay");
  for record in &records {
    assert!(!matches!(record.verdict, Verdict::Mismatch(_)), "{}: {:?}", record.at, record.verdict);
  }
  assert_eq!((records[7].inputs, &records[7].verdict), (1, &Verdict::Match));
  assert_eq!((records[9].inputs, &records[9].verdict), (1, &Verdict::Match), "the later fresh poll still applies");
}

/// ネガティブ対照（REV38-004）：Quint では昇格の閾値に届いていないのに Rust が昇格したら、タイマーの空振りの確認で
/// 不一致にする。`sc004` のタスク 2 の Quint の `pr_opened_at` を 3601 に遅らせると、#11 の前の確認で Quint に昇格の
/// 対象がなく、`StalePrSweep` で Rust だけが（PR の更新から 3601 秒たったので）昇格する。
#[test]
fn a_promotion_before_the_quint_threshold_is_reported_as_a_mismatch() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc004FourTierPriorityTest").expect("sc004");
  let mut states = corpus.states.clone();
  for task in states.iter_mut().flatten().filter_map(|s| s.tasks.get_mut(&2)) {
    if task.pr_opened_at.is_some() {
      task.pr_opened_at = Some(3601);
    }
  }
  let records = TraceReplay::run(&corpus.name, &corpus.steps, &states).expect("replay");
  for record in &records[..11] {
    assert!(!matches!(record.verdict, Verdict::Mismatch(_)), "{}: {:?}", record.at, record.verdict);
  }
  assert!(
    matches!(&records[11].verdict, Verdict::Mismatch(d) if d.contains("timer probe") && d.contains("StalePrRecovery")),
    "got {:?}",
    records[11].verdict
  );
}
