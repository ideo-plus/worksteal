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

const MAIN_TRACES: usize = 54;
const OBSERVE_TRACES: usize = 3;
const RANDOM_TRACES: usize = 20;
/// 主コーパスの `.fail()` 14 ステップの内訳：Rust も拒否する（状態不変で、応答は action ごとに `refusal_reply` の
/// とおり）9 件、計画専用の `PLAN_ONLY_ASSIGN` 3 件、構造上写せない名前付きの 2 件。
const REJECTED_FAIL_STEPS: usize = 9;
/// 計画専用（`dry_run`・観測モード）の間の割当とスティールの `.fail()`。Rust は読み取り専用の計画に替える。
const PLAN_ONLY_ASSIGN: [&str; 3] =
  ["sc026DryRunAssignFailTest#2", "sc048ObserveAssignFailTest#2", "observeStealEscalateFailTest#7"];
/// 同じ巡の同じリポジトリの 2 件目の計画。巡ごと・リポジトリごとに 1 件の規則は計画の核の巡回が持ち（`PlanSchedule`
/// は巡を持たない読み取り）、`tests/shell/planning_core_scenarios.rs` が確かめる。
const PLAN_HEAD_SECOND: &str = "planHeadSecondPlanSameRepoFailTest#5";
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
  assert_eq!(failing.len(), REJECTED_FAIL_STEPS + PLAN_ONLY_ASSIGN.len() + 2, "the .fail() steps of the main corpus");
  let mut rejected = 0;
  for record in failing {
    match record.at.as_str() {
      // 計画専用の間の割当は読み取り専用の計画に替えるので、状態が変わらないのは構造上当然（拒否の一致ではない）。
      | at if PLAN_ONLY_ASSIGN.contains(&at) => assert!(
        record.verdict == Verdict::Match
          && !record.replies.is_empty()
          && record.replies.iter().all(|r| matches!(r, ControlReply::Planned(_))),
        "{at}: {:?} {:?}",
        record.verdict,
        record.replies
      ),
      // 状態を持たない計画は 1 件目と同じ同 tier のタスクを選ぶ（同 tier の順序は仕様にない）。起動は 0 件のまま。
      | PLAN_HEAD_SECOND => assert!(
        matches!(record.verdict, Verdict::Match | Verdict::Undecidable(Undecidable::SameTierTieBreak))
          && record.launches == 0,
        "{PLAN_HEAD_SECOND}: {:?} launches {}",
        record.verdict,
        record.launches
      ),
      // Rust の割当の入力には旧担当の指定がない。
      | STEAL_WRONG_OLD_WORKER => {
        assert_eq!(record.verdict, Verdict::Undecidable(Undecidable::OldWorkerNotAnInput), "{STEAL_WRONG_OLD_WORKER}")
      },
      | at => {
        let refused = record.inputs > 0 && record.launches == 0 && refusal_reply(record);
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
  assert_eq!(
    rejected, REJECTED_FAIL_STEPS,
    "9 rejections + {PLAN_ONLY_ASSIGN:?} + {PLAN_HEAD_SECOND} + {STEAL_WRONG_OLD_WORKER}"
  );
  for action in SINGLE_SHOT {
    assert!(coverage.decidable_of(action) >= 1, "{action} is not decidably replayed in the main corpus");
  }
}

/// `.fail()` のステップの応答が拒否に当たるか。`pushToLocalDeque` は `Rejected` だけ。割当（`ScheduleWorker`）は
/// `Rejected` か、割り当てるタスクがなかった `Accepted`（起動命令がないことは呼び出し側で確かめる）。ハートビートの
/// 標本（延長しない評価・失効しない評価）は応答を返さない。
fn refusal_reply(record: &StepRecord) -> bool {
  let rejected = record.replies.iter().any(|r| matches!(r, ControlReply::Rejected(_)));
  match record.action {
    | "pushToLocalDeque" => rejected,
    | "heartbeatExtend" | "heartbeatExpireLease" => record.replies.is_empty(),
    | _ => rejected || (!record.replies.is_empty() && record.replies.iter().all(|r| *r == ControlReply::Accepted)),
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

/// 観測モードのコーパス（SC-048 の取り込みと計画、スティールの計画の引き継ぎとエスカレーションの分岐）。
#[test]
fn observe_corpus_replays_without_mismatch() {
  let corpora = Corpus::observe().unwrap_or_else(|e| panic!("{e}"));
  assert_eq!(corpora.len(), OBSERVE_TRACES);
  let records = replay_all(&corpora);
  let coverage = coverage_of(&records);
  eprintln!("observe corpus\n{}", coverage.report());
  assert!(coverage.mismatches().is_empty(), "mismatches:\n{}", coverage.mismatches().join("\n"));
  for action in ["setObserveMode", "dryRunEvaluate", "dryRunEvaluateSteal", "beginPlanRound"] {
    assert!(records.iter().any(|r| r.action == action && r.verdict == Verdict::Match), "{action} is replayed");
  }
}

#[test]
fn every_action_is_decidably_replayed() {
  let mut records = replay_all(&Corpus::main().unwrap_or_else(|e| panic!("{e}")));
  records.extend(replay_all(&Corpus::random().unwrap_or_else(|e| panic!("{e}"))));
  records.extend(replay_all(&Corpus::observe().unwrap_or_else(|e| panic!("{e}"))));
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

/// REV38-013：Quint の昇格は PR の紐付け時刻（`pr_opened_at`）から、Rust は PR の最終更新（`pr_updated_at`）から数える。
/// `sc004` の #9（3601 秒進める）の前に、タスク 2 の PR の `ObsPrOpen` のポーリングを差し込んだ派生トレース。Rust の
/// `pr_updated_at` だけが 1 秒進むので、#11 の時点で Quint は昇格し Rust は昇格しない。これは時計の違いであって
/// 不一致ではないので、判定不能として打ち切る。
#[test]
fn a_promotion_measured_from_a_refreshed_pr_is_undecidable() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc004FourTierPriorityTest").expect("sc004");
  let (mut steps, mut states) = (corpus.steps.clone(), corpus.states.clone());
  let seq = states[9].as_ref().and_then(|s| s.tasks.get(&2)).expect("task 2 before #9").last_obs_seq + 1;
  let seq_u64 = u64::try_from(seq).expect("seq");
  let observe = ActionCall::ObserveGitHub {
    key: 2,
    kind: Some(ObservationKind::Open),
    seq: seq_u64,
    obs_time: 0,
    wh_id: 0,
    is_poll: true,
  };
  steps.insert(9, (observe, false));
  let inserted = states[9].clone();
  states.insert(10, inserted);
  for task in states[10..].iter_mut().flatten().filter_map(|s| s.tasks.get_mut(&2)) {
    task.last_obs_seq = task.last_obs_seq.max(seq);
  }
  let records = TraceReplay::run(&corpus.name, &steps, &states).expect("replay");
  for record in &records {
    assert!(!matches!(record.verdict, Verdict::Mismatch(_)), "{}: {:?}", record.at, record.verdict);
  }
  assert_eq!((records[9].inputs, &records[9].verdict), (1, &Verdict::Match), "the poll refreshes pr_updated_at");
  assert_eq!(records[12].action, "promoteStalePr");
  assert!(matches!(records[12].verdict, Verdict::Undecidable(_)), "got {:?}", records[12].verdict);
}

/// REV38-014：Webhook の後のポーリングの取得時刻は、Quint の順序（`obs_time` と Webhook の `obs_time` の大小）を保って
/// Rust の時刻へ写す。`sc031And032` の #4 の Webhook の `obs_time` を 90（受信は 100）にし、#9 のポーリングの
/// `obs_time` を Webhook と同じ 90 にした派生トレース。Quint は等しい時刻のポーリングを受け付けるので、Rust にも
/// 受け付けさせる。#7（`obs_time` 50 の厳密に古いポーリング）は従来どおり両方で捨てる。
#[test]
fn a_poll_at_the_webhook_observation_time_is_applied() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc031And032TwoStageObservationTest").expect("sc031");
  let (mut steps, mut states) = (corpus.steps.clone(), corpus.states.clone());
  for index in [4, 5, 9] {
    if let ActionCall::ObserveGitHub { obs_time, .. } = &mut steps[index].0 {
      *obs_time = 90;
    } else {
      panic!("#{index} is not observeGitHub");
    }
  }
  for task in states.iter_mut().flatten().filter_map(|s| s.tasks.get_mut(&1)) {
    if task.last_webhook_observed_at == 100 {
      task.last_webhook_observed_at = 90;
    }
  }
  let records = TraceReplay::run(&corpus.name, &steps, &states).expect("replay");
  for record in &records {
    assert!(!matches!(record.verdict, Verdict::Mismatch(_)), "{}: {:?}", record.at, record.verdict);
  }
  assert_eq!((records[7].inputs, &records[7].verdict), (1, &Verdict::Match), "a strictly older poll is dropped");
  assert_eq!((records[9].inputs, &records[9].verdict), (1, &Verdict::Match), "a poll at the webhook time applies");
}

/// REV38-015：`observeGitHub` の一致は、Rust へ観測を送ったときだけ数える（PR のないタスクの観測・送っていない
/// 重複の Webhook は判定不能）。
#[test]
fn every_matched_observation_sent_an_input() {
  let mut records = replay_all(&Corpus::main().unwrap_or_else(|e| panic!("{e}")));
  records.extend(replay_all(&Corpus::random().unwrap_or_else(|e| panic!("{e}"))));
  let unsent: Vec<&str> = records
    .iter()
    .filter(|r| r.action == "observeGitHub" && r.verdict == Verdict::Match && r.inputs == 0)
    .map(|r| r.at.as_str())
    .collect();
  assert!(unsent.is_empty(), "observeGitHub matched without an input: {unsent:?}");
}

/// REV38-016：`sc028` の別リポジトリのタスクの割当は、そのタスクのリポジトリへ当のワーカーの割当を送り、Rust が
/// 拒否することで境界を直接確かめる。
#[test]
fn a_cross_repository_assignment_is_rejected_by_the_runtime() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc028CrossRepoAssignFailTest").expect("sc028");
  let records = TraceReplay::run(&corpus.name, &corpus.steps, &corpus.states).expect("replay");
  let record = &records[5];
  assert_eq!(record.verdict, Verdict::Match, "{}", record.at);
  assert!(
    record.inputs == 1 && record.replies.iter().any(|r| matches!(r, ControlReply::Rejected(_))),
    "{}: {} inputs {:?}",
    record.at,
    record.inputs,
    record.replies
  );
}

/// REV38-018：閉じ確認待ちのタスクの Issue が猶予の前に一部だけ閉じたら、Quint が完了にしなくてもその時点の部分的な
/// 取り直しを Rust へ送り、Rust も完了にせず警告もしないことを確かめる。`sc043` の #4（Issue 1 の閉鎖）を #5（マージ）
/// の後へ移した派生トレース（マージの時点では Issue 1 も開いている）。
#[test]
fn a_partial_close_before_the_grace_deadline_is_verified() {
  let corpora = Corpus::main().unwrap_or_else(|e| panic!("{e}"));
  let corpus = corpora.iter().find(|c| c.name == "sc043IssueCloseLeakWarningAndResolveTest").expect("sc043");
  let (mut steps, mut states) = (corpus.steps.clone(), corpus.states.clone());
  steps.swap(4, 5);
  let mut merged_with_both_open = states[6].clone().expect("state after the merge");
  merged_with_both_open.github.closed_issues.remove(&1);
  states[5] = Some(merged_with_both_open);
  let records = TraceReplay::run(&corpus.name, &steps, &states).expect("replay");
  for record in &records {
    assert!(!matches!(record.verdict, Verdict::Mismatch(_)), "{}: {:?}", record.at, record.verdict);
  }
  assert_eq!(records[5].action, "syncGitHubCloseIssue");
  assert_eq!((records[5].inputs, &records[5].verdict), (3, &Verdict::Match), "2 repo snapshots + the task's issues");
  assert_eq!(records[8].verdict, Verdict::Match, "the final close still completes the task");
}
