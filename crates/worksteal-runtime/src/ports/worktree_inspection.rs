//! 作業ツリーの検査結果。

use worksteal_domain::{TimestampSecs, WorktreeState};

/// 再割当の前に読む作業ツリーの検査結果。
///
/// 引き継ぎの安全条件 S1（旧担当がもう書き込まない）の判定は 2 者で分担する。
/// Git アダプタは作業ツリー内で動くプロセスと進行中の Git 操作のマーカー（rebase・merge など）を調べ、
/// その結果を `unpushed_safe` に含める。旧ワーカーが終了済み（exited）であることは Orca の状態を持つ核が確かめ、
/// この検査結果と合成してから引き継ぎを判定する。アダプタ単独の `unpushed_safe == true` は S1 の成立を意味しない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeInspection {
  /// 作業ツリーの状態（PR の有無と未 push 差分）。
  pub state: WorktreeState,
  /// アダプタ側の安全条件の論理積（作業ツリー内プロセスなし・操作マーカーなしなど）。
  pub unpushed_safe: bool,
  /// 検査した時刻。
  pub inspected_at: TimestampSecs,
  /// 最新の変更を push したリモート作業ブランチの実名（`NoPrWithPushedBranch` のとき。核は名前を推測しない）。
  pub pushed_branch: Option<String>,
}

impl WorktreeInspection {
  /// Git 側で既存ツリーの引き継ぎ条件を満たすか。
  pub(crate) fn safe_existing_handover(&self) -> bool {
    self.unpushed_safe && self.state == WorktreeState::NoPrWithUnpushedLocalDiff
  }
}
