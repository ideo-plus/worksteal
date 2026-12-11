//! action ごとの判定可能件数と判定不能率。
//!
//! 判定不能率の分母は「状態を変えたステップ」（Quint の前後の状態が `ghost` を除いて異なるもの）。分子は判定不能の
//! ステップと、打ち切りの後に残った状態を変えるステップ（`AfterTruncation`）の合計。
//!
//! 一致は「入力を送った一致」と「入力なしの一致」（`advanceTime`・`setDryRun`・`updateWorktreeState`・PR のない
//! タスクの観測など、Rust へ何も送らずに射影が一致したもの）に分けて数える。判定不能率は、全体の率に加えて、
//! 状態を変えた入力なしの一致を分母から除いた参考値も出す。

use std::collections::BTreeMap;

use crate::action_call::ActionCall;
use crate::step_record::StepRecord;
use crate::undecidable::Undecidable;
use crate::verdict::Verdict;

/// 集計。
#[derive(Debug, Default)]
pub struct Coverage {
  decidable: BTreeMap<&'static str, usize>,
  matched_without_input: BTreeMap<&'static str, usize>,
  changed_without_input: BTreeMap<&'static str, usize>,
  undecidable: BTreeMap<&'static str, usize>,
  changed: BTreeMap<&'static str, usize>,
  changed_undecidable: BTreeMap<&'static str, usize>,
  reasons: BTreeMap<Undecidable, usize>,
  examples: BTreeMap<Undecidable, Vec<String>>,
  mismatches: Vec<String>,
}

impl Coverage {
  /// 記録を足す。
  pub fn add(&mut self, records: &[StepRecord]) {
    for record in records {
      match &record.verdict {
        | Verdict::Match => {
          *self.decidable.entry(record.action).or_default() += 1;
          if record.inputs == 0 {
            *self.matched_without_input.entry(record.action).or_default() += 1;
            if record.changed {
              *self.changed_without_input.entry(record.action).or_default() += 1;
            }
          }
        },
        | Verdict::Mismatch(detail) => self.mismatches.push(format!("{} {}: {detail}", record.at, record.action)),
        | Verdict::Undecidable(reason) => {
          *self.undecidable.entry(record.action).or_default() += 1;
          *self.reasons.entry(*reason).or_default() += 1;
          let examples = self.examples.entry(*reason).or_default();
          if examples.len() < 3 && *reason != Undecidable::AfterTruncation {
            examples.push(record.at.clone());
          }
        },
      }
      if record.changed {
        *self.changed.entry(record.action).or_default() += 1;
        if matches!(record.verdict, Verdict::Undecidable(_)) {
          *self.changed_undecidable.entry(record.action).or_default() += 1;
        }
      }
    }
  }

  /// 不一致の説明。
  pub fn mismatches(&self) -> &[String] {
    &self.mismatches
  }

  /// 判定可能に再生した件数が 0 の action。
  pub fn undecided_actions(&self) -> Vec<&'static str> {
    ActionCall::NAMES.iter().copied().filter(|name| self.decidable.get(name).copied().unwrap_or(0) == 0).collect()
  }

  /// 判定可能に再生した件数。
  pub fn decidable_of(&self, action: &str) -> usize {
    self.decidable.get(action).copied().unwrap_or(0)
  }

  /// 入力を送って一致した件数。
  pub fn matched_with_input_of(&self, action: &str) -> usize {
    self.decidable_of(action) - self.matched_without_input.get(action).copied().unwrap_or(0)
  }

  /// 状態を変えたステップのうち入力なしで一致した件数。
  pub fn changed_without_input(&self) -> usize {
    self.changed_without_input.values().sum()
  }

  /// (分子, 分母)。
  pub fn undecidable_ratio(&self) -> (usize, usize) {
    (self.changed_undecidable.values().sum(), self.changed.values().sum())
  }

  /// 表にして返す（標準エラーに出す）。
  pub fn report(&self) -> String {
    let (numerator, denominator) = self.undecidable_ratio();
    let without_input = self.changed_without_input();
    let mut out = format!(
      "undecidable rate: {numerator}/{denominator} state-changing steps \
       (reference without the {without_input} no-input matches: {numerator}/{})\n",
      denominator - without_input
    );
    out.push_str(
      "action                     decidable  with-input  no-input undecidable changed changed-no-input changed-undecidable\n",
    );
    for name in ActionCall::NAMES {
      let get = |map: &BTreeMap<&'static str, usize>| map.get(name).copied().unwrap_or(0);
      let (changed, changed_undecidable) = (get(&self.changed), get(&self.changed_undecidable));
      let warn = if changed > 0 && changed_undecidable * 5 > changed { "  <- over 20%" } else { "" };
      out.push_str(&format!(
        "{name:<26} {:>9} {:>11} {:>9} {:>11} {changed:>7} {:>16} {changed_undecidable:>19}{warn}\n",
        get(&self.decidable),
        self.matched_with_input_of(name),
        get(&self.matched_without_input),
        get(&self.undecidable),
        get(&self.changed_without_input),
      ));
    }
    out.push_str("undecidable reasons:\n");
    for (reason, count) in &self.reasons {
      let examples = self.examples.get(reason).map(|e| e.join(", ")).unwrap_or_default();
      out.push_str(&format!("  {reason:?}: {count}  {examples}\n"));
    }
    out
  }
}
