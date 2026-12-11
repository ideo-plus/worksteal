//! Quint が持ち、核が持たない事実（作業ツリー・Issue のラベル・PR の状態・dry-run の旗・D4 保留）をハーネスが写す。

use std::collections::{BTreeMap, BTreeSet};

use worksteal_domain::ObservedGitHubState;

use crate::projection::HeldTasks;
use crate::quint_worktree::QuintWorktree;

/// ハーネス側の写し。
#[derive(Debug, Default, Clone)]
pub struct HarnessMirror {
  /// Quint のタスク → 作業ツリーの状態と安全 4 条件（`FakeGitWorktree` の検査結果にする）。
  pub worktrees: BTreeMap<u64, (QuintWorktree, bool)>,
  /// 除外ラベルの付いた Issue。
  pub labelled: BTreeSet<u64>,
  /// Quint の PR → GitHub 上の状態（`FakeGitHub` に置く）。
  pub pr_states: BTreeMap<u64, ObservedGitHubState>,
  /// D4 保留中のタスク。
  pub held: HeldTasks,
  /// D8：Quint の前状態で回復 tier（`recovery_tier = Some`）を観測したことのあるタスク。
  pub ever_recovered: BTreeSet<u64>,
  /// Quint の `dry_run`（核には写さない。割当の入力を読み取り専用の計画に替える）。
  pub dry_run: bool,
  /// 再読込の縮小で Rust がスロットを捨てた Quint のワーカー（拡大で Rust が足したスロットに結び直すまで比べない）。
  pub detached: BTreeSet<u64>,
  /// Quint が受け付けた `webhook_id` → Rust へ送った `delivery_id_hash`（重複の再送に同じハッシュを使う）。
  pub deliveries: BTreeMap<u64, u64>,
  /// 新しい `delivery_id_hash` を作った数（`delivery_id_hash("mbt-delivery-<n>")`）。
  pub delivery_count: u64,
}
