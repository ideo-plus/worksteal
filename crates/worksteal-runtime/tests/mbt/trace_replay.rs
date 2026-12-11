//! 1 本のトレースの再生：各ステップを Rust に写し、射影・計数の増分・Outbox の中断（D2）を比べる。

use std::collections::BTreeSet;

use worksteal_domain::{DomainError, TaskState};
use worksteal_runtime::{ControlReply, GatewayError, RuntimeCounters, RuntimeInput, TimerInput};

use crate::action_call::ActionCall;
use crate::action_driver::ActionDriver;
use crate::applied::Applied;
use crate::harness_mirror::HarnessMirror;
use crate::harness_world::HarnessWorld;
use crate::projection::{D8Tasks, ProjectedState, keeps_recovery_tier};
use crate::quint_metrics::QuintMetrics;
use crate::quint_state::QuintState;
use crate::step_record::StepRecord;
use crate::undecidable::Undecidable;
use crate::verdict::Verdict;

/// Quint の `stale_pr_threshold_sec`。
const STALE_PR_THRESHOLD: i128 = 3600;

/// 再生する 1 ステップ（呼び出しと `.fail()` の有無）。
pub type PlannedStep = (ActionCall, bool);

/// 1 本のトレースの再生。
pub struct TraceReplay {
  world: HarnessWorld,
  mirror: HarnessMirror,
  truncated: bool,
}

/// ステップの前に取る Rust 側の計数。
struct Before {
  counters: RuntimeCounters,
  notices: Vec<(String, String)>,
}

impl TraceReplay {
  /// Quint の `init` に合わせた世界で始める。
  pub fn start() -> Result<Self, String> {
    Ok(Self { world: HarnessWorld::start()?, mirror: HarnessMirror::default(), truncated: false })
  }

  /// トレースを再生する。`states[0]` は `init`、`states[i + 1]` はステップ `i` の次状態（`.fail()` なら `None`）。
  pub fn run(name: &str, steps: &[PlannedStep], states: &[Option<QuintState>]) -> Result<Vec<StepRecord>, String> {
    if states.len() != steps.len() + 1 {
      return Err(format!("{name}: {} states for {} steps", states.len(), steps.len()));
    }
    for (index, (_, expect_fail)) in steps.iter().enumerate() {
      if *expect_fail != states[index + 1].is_none() {
        return Err(format!(
          "{name}#{index}: expect_fail is {expect_fail} but the next state is disabled: {}",
          !expect_fail
        ));
      }
    }
    let mut replay = Self::start()?;
    let first = states.first().and_then(Option::as_ref).ok_or("missing init state")?;
    replay.check_init(first).map_err(|error| format!("{name} init: {error}"))?;
    let mut current = first.clone();
    let mut records = Vec::new();
    for (index, (call, expect_fail)) in steps.iter().enumerate() {
      let post = states.get(index + 1).ok_or_else(|| format!("{name}: missing state {}", index + 1))?.as_ref();
      let at = format!("{name}#{index}");
      let launched_before = replay.world.launch_count()?;
      let (verdict, inputs, replies) =
        replay.step(call, &current, post).map_err(|error| format!("{at} {}: {error}", call.name()))?;
      let launches = replay.world.launch_count()?.saturating_sub(launched_before);
      let changed = post.is_some_and(|p| p.changed_from(&current));
      let action = call.name();
      records.push(StepRecord { at, action, changed, expect_fail: *expect_fail, verdict, inputs, replies, launches });
      if let Some(post) = post {
        current = post.clone();
      }
    }
    Ok(records)
  }

  fn check_init(&self, init: &QuintState) -> Result<(), String> {
    let quint = ProjectedState::from_quint(init, &BTreeSet::new(), &BTreeSet::new());
    let rust = ProjectedState::from_rust(&self.world, &BTreeSet::new(), &self.mirror.held)?;
    quint.diff(&rust).map_or(Ok(()), Err)
  }

  fn step(
    &mut self,
    call: &ActionCall,
    pre: &QuintState,
    post: Option<&QuintState>,
  ) -> Result<(Verdict, usize, Vec<ControlReply>), String> {
    if self.truncated {
      return Ok((Verdict::Undecidable(Undecidable::AfterTruncation), 0, Vec::new()));
    }
    self.mirror.ever_recovered.extend(pre.tasks.values().filter(|t| t.recovery_tier.is_some()).map(|t| t.key));
    if let Some(detail) = self.probe_timers(pre)? {
      self.truncated = true;
      return Ok((Verdict::Mismatch(detail), 0, Vec::new()));
    }
    let before = Before { counters: self.world.core()?.view().counters(), notices: self.world.escalation_notices() };
    let mut driver = ActionDriver { world: &mut self.world, mirror: &mut self.mirror, pre, post, inputs: 0 };
    let applied = driver.apply(call)?;
    let inputs = driver.inputs;
    match applied {
      | Applied::Skipped(reason) => {
        self.truncated = reason.truncates();
        Ok((Verdict::Undecidable(reason), inputs, Vec::new()))
      },
      | Applied::Mismatch(detail) => {
        self.truncated = true;
        Ok((Verdict::Mismatch(detail), inputs, Vec::new()))
      },
      | Applied::Sent(replies) => {
        let mut verdict = self.compare(pre, post, &before, &replies)?;
        if let (ActionCall::AdvanceTime(_), Some(post), Verdict::Match) = (call, post, &verdict)
          && let Some(detail) = self.probe_timers(post)?
        {
          verdict = Verdict::Mismatch(detail);
        }
        // 不一致の後の比較は連鎖した差分しか示さないので、最初の不一致でトレースを打ち切る。
        self.truncated = matches!(verdict, Verdict::Mismatch(_));
        Ok((verdict, inputs, replies))
      },
    }
  }

  /// REV38-004：タイマーの一括 action の負の側。`state` で昇格の対象（`promoteStalePr` を起こせるタスク）がなければ
  /// `StalePrSweep` を、期限の来た `Cooldown` も D4 保留もなければ `CooldownSweep` を `state` の時刻で送り、Rust の状態と
  /// 計数が `state` のまま変わらないことを確かめる（早すぎる昇格・冷却の解除を捉える）。送った入力は action の入力に
  /// 数えない。食い違えばその説明。
  fn probe_timers(&mut self, state: &QuintState) -> Result<Option<String>, String> {
    let now = i128::from(state.now);
    let promotable = state.tasks.values().any(|t| {
      t.state == TaskState::Queued
        && t.pr_number.is_some()
        && t.recovery_tier.is_none()
        && t.pr_opened_at.is_some_and(|at| now - at > STALE_PR_THRESHOLD)
    });
    let cooling_due = state.tasks.values().any(|t| t.state == TaskState::Cooldown && now >= t.cooldown_until);
    let mut timers = Vec::new();
    if !promotable {
      timers.push(TimerInput::StalePrSweep);
    }
    if !cooling_due && self.mirror.held.is_empty() {
      timers.push(TimerInput::CooldownSweep);
    }
    if timers.is_empty() {
      return Ok(None);
    }
    let before = Before { counters: self.world.core()?.view().counters(), notices: self.world.escalation_notices() };
    for timer in &timers {
      self.world.drive(RuntimeInput::Timer(*timer), state.now)?;
    }
    Ok(match self.compare(state, None, &before, &[])? {
      | Verdict::Mismatch(detail) => Some(format!("timer probe {timers:?} at {}: {detail}", state.now)),
      | _ => None,
    })
  }

  fn compare(
    &self,
    pre: &QuintState,
    post: Option<&QuintState>,
    before: &Before,
    replies: &[ControlReply],
  ) -> Result<Verdict, String> {
    let expected = post.unwrap_or(pre);
    let d8: D8Tasks = expected
      .tasks
      .values()
      .filter(|t| t.recovery_tier.is_none() && self.mirror.ever_recovered.contains(&t.key))
      .map(|t| t.key)
      .filter(|k| self.world.task(*k).is_some_and(|(_, t)| keeps_recovery_tier(t)))
      .collect();
    let quint = ProjectedState::from_quint(expected, &d8, &self.mirror.detached);
    let rust = ProjectedState::from_rust(&self.world, &d8, &self.mirror.held)?;
    let mut problems: Vec<String> = quint.diff(&rust).into_iter().collect();
    let quint_delta = post.map_or_else(QuintMetrics::default, |post| post.metrics.since(pre.metrics));
    let rust_delta = self.rust_delta(before, replies)?;
    if quint_delta != rust_delta {
      problems.push(format!("counter increments: quint {quint_delta:?} rust {rust_delta:?}"));
    }
    problems.extend(self.interrupt_problems(expected)?);
    Ok(if problems.is_empty() { Verdict::Match } else { Verdict::Mismatch(problems.join("; ")) })
  }

  /// Rust 側の計数の増分（Quint の 7 計数の形。キー重複は Rust に入力がないので常に 0）。
  fn rust_delta(&self, before: &Before, replies: &[ControlReply]) -> Result<QuintMetrics, String> {
    let after = self.world.core()?.view().counters();
    let rejected = |error: DomainError| {
      replies.iter().filter(|r| **r == ControlReply::Rejected(GatewayError::Rejected(error))).count() as u64
    };
    let new_notices: Vec<(String, String)> =
      self.world.escalation_notices().into_iter().filter(|n| !before.notices.contains(n)).collect();
    Ok(QuintMetrics {
      stale_epoch_rejections: after.stale_epoch_rejections.saturating_sub(before.counters.stale_epoch_rejections),
      duplicate_key_rejections: 0,
      issue_conflict_rejections: rejected(DomainError::IssueAlreadyOwned),
      pr_conflict_rejections: rejected(DomainError::PrAlreadyLinked),
      reload_failures: after.config_reload_failures.saturating_sub(before.counters.config_reload_failures),
      lieutenant_notifications: new_notices.len() as u64,
      close_leak_warnings: new_notices.iter().filter(|(_, reason)| reason == "UnclosedIssuesAfterMerge").count() as u64,
    })
  }

  /// D2：Quint が中断した世代 ⊆ Rust の Outbox の `InterruptWorker` の世代。Rust が中断した世代は有効なリースの世代でない。
  fn interrupt_problems(&self, expected: &QuintState) -> Result<Vec<String>, String> {
    let rust: BTreeSet<u64> = self.world.interrupt_epochs()?.into_iter().collect();
    let quint: BTreeSet<u64> = expected.workers.values().flat_map(|w| w.interrupted_epochs.iter().copied()).collect();
    let mut out = Vec::new();
    let missing: Vec<&u64> = quint.difference(&rust).collect();
    if !missing.is_empty() {
      out.push(format!("D2: Quint interrupted epochs {missing:?} have no InterruptWorker row"));
    }
    let core = self.world.core()?;
    let live: BTreeSet<u64> = core
      .view()
      .scheduler()
      .pools
      .iter()
      .flat_map(|pool| pool.tasks.iter().filter_map(|t| t.active_lease.map(|l| l.epoch.get())))
      .collect();
    let interrupted_live: Vec<&u64> = rust.intersection(&live).collect();
    if !interrupted_live.is_empty() {
      out.push(format!("D2: InterruptWorker for live lease epochs {interrupted_live:?}"));
    }
    Ok(out)
  }
}
