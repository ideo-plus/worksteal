//! `claude-start-gate check` の結果を起動前ゲートの判定へ写す純関数。

use crate::{GateDenial, ProcessOutcome, StartGateVerdict};

/// 標準出力の 1 行目に含まれる文言と拒否理由の対応。上から順に照合する。
/// `全体の最後の1本は … に取ってある` は `全体` と `取ってある` を両方含むので、`Reserved` を `GlobalLimit` より先に置く。
const DENIALS: [(&str, GateDenial); 7] = [
  ("レート制限", GateDenial::Cooldown),
  ("取ってある", GateDenial::Reserved),
  ("秒あける", GateDenial::MinGap),
  ("1プロジェクト", GateDenial::RepoLimit),
  ("合算上限", GateDenial::RepoLimit),
  ("Claude 上限", GateDenial::RepoLimit),
  ("全体", GateDenial::GlobalLimit),
];

/// 終了コード 0 → `Allowed`。1 → 1 行目の文言で理由を選び、どれにも当たらなければ `GateFailed`。
/// それ以外の終了コード・期限切れ・起動失敗・シグナル終了 → `Denied(GateFailed)`。
pub fn classify_gate_denial(outcome: &ProcessOutcome) -> StartGateVerdict {
  let ProcessOutcome::Exited { code, stdout, .. } = outcome else {
    return StartGateVerdict::Denied(GateDenial::GateFailed);
  };
  match code {
    | 0 => StartGateVerdict::Allowed,
    | 1 => {
      let text = String::from_utf8_lossy(stdout);
      let first = text.lines().next().unwrap_or_default();
      let denial = DENIALS.iter().find(|(word, _)| first.contains(word)).map_or(GateDenial::GateFailed, |(_, d)| *d);
      StartGateVerdict::Denied(denial)
    },
    | _ => StartGateVerdict::Denied(GateDenial::GateFailed),
  }
}

#[cfg(test)]
mod tests {
  use std::io;

  use proptest::prelude::*;

  use super::classify_gate_denial;
  use crate::{GateDenial, ProcessOutcome, StartGateVerdict};

  fn exited(code: i32, stdout: &str) -> ProcessOutcome {
    ProcessOutcome::Exited { code, stdout: stdout.as_bytes().to_vec(), stderr: Vec::new(), truncated: false }
  }

  fn denial(stdout: &str) -> StartGateVerdict {
    classify_gate_denial(&exited(1, stdout))
  }

  #[test]
  fn maps_each_message_of_the_gate_script() {
    use GateDenial::*;
    let cases = [
      ("NG: レート制限のあとの待ち（あと 12 分）。枠が戻るまで待つ", Cooldown),
      ("NG: worksteal ではもう Claude のワーカーが 3 本動いている（Claude 上限 3 本まで、合算 4/6 本）", RepoLimit),
      ("NG: worksteal ではもうワーカーが 6 本動いている（合算上限 6 本まで、Claude 2/3 本）", RepoLimit),
      ("NG: takt ではもう Claude のワーカーが 2 本動いている（1プロジェクト 2 本まで）", RepoLimit),
      ("NG: worksteal を除く全体で Claude のワーカーが 8 本（上限 8）", GlobalLimit),
      ("NG: 全体の最後の1本は takt（0本で待っている）に取ってある（あと 30 分）", Reserved),
      ("NG: 前の起動から 12 秒（60 秒あける）", MinGap),
      ("unexpected", GateFailed),
      ("", GateFailed),
    ];
    for (line, expected) in cases {
      assert_eq!(denial(&format!("{line}\nsecond line 全体")), StartGateVerdict::Denied(expected), "{line}");
    }
  }

  #[test]
  fn only_exit_zero_allows() {
    assert_eq!(classify_gate_denial(&exited(0, "OK: 全体 1/8 本")), StartGateVerdict::Allowed);
    assert_eq!(classify_gate_denial(&exited(2, "unknown")), StartGateVerdict::Denied(GateDenial::GateFailed));
    for outcome in
      [ProcessOutcome::TimedOut, ProcessOutcome::Signaled, ProcessOutcome::SpawnFailed(io::ErrorKind::NotFound)]
    {
      assert_eq!(classify_gate_denial(&outcome), StartGateVerdict::Denied(GateDenial::GateFailed));
    }
  }

  proptest! {
    #[test]
    fn never_panics(code in any::<i32>(), out in prop::collection::vec(any::<u8>(), 0..128)) {
      let outcome = ProcessOutcome::Exited { code, stdout: out, stderr: Vec::new(), truncated: false };
      let verdict = classify_gate_denial(&outcome);
      prop_assert_eq!(verdict == StartGateVerdict::Allowed, code == 0);
    }
  }
}
