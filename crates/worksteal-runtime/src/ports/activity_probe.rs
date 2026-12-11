//! 1 ティック分の作業ツリーの活動の観測結果。

use super::{PortError, WorktreeActivity};

/// 作業ツリーごとの活動と、プロセスの走査（`lsof`）の失敗。走査が失敗しても、別に読める heavy-queue の札の有無は
/// `activities` に残す（プロセスの有無だけを「なし」に倒す）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ActivityProbe {
  /// 問い合わせた作業ツリーと同じ順の活動。
  pub activities: Vec<WorktreeActivity>,
  /// プロセスの走査の失敗（呼び出し側が数えてログに出す）。
  pub process_scan_failure: Option<PortError>,
}
