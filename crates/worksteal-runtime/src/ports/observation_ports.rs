//! 観測（読み取り）だけのポートの借用の束。観測モードのループと、本番のループの標本採り・ポーリングが使う。

use super::{GitHubPort, HostBudgetPort, OrcaStatusPort};

/// 読み取り専用のポートの束。3 つの trait は読み取り専用であり続けること（書き込みを足すと、観測モードが型の上で
/// 書き込みを持たないという保証が崩れる）。
pub struct ObservationPorts<'a> {
  /// GitHub の状態の取得。
  pub github: &'a mut dyn GitHubPort,
  /// ホスト資源の標本。
  pub host: &'a mut dyn HostBudgetPort,
  /// Orca ワーカーの状態（`worker-show`）。
  pub orca: &'a mut dyn OrcaStatusPort,
}
