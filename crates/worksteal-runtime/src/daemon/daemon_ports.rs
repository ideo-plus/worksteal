//! ループに貸すポートの持ち主。本番のポートは再読込のたびに新しい設定から組み直す（REV46-002）。

use crate::{ConfigViolation, PortBundle, ValidatedConfig};

/// ループが使うポートの持ち主。
pub trait DaemonPorts: Sized {
  /// ループに貸すポートの束。
  fn bundle(&mut self) -> PortBundle<'_>;

  /// 再読込の候補 `config` に合わせて組み直したポートを返す。組み直さない持ち主（試験のフェイク）は `Ok(None)`。
  /// 組めなければ違反を返し、ループは再読込ごと拒否する（現行の設定とポートはどちらも変わらない）。
  fn rebuild(&self, config: &ValidatedConfig) -> Result<Option<Self>, ConfigViolation>;
}

/// 借りたポートの束は組み直さない（試験のフェイク向け）。
impl DaemonPorts for PortBundle<'_> {
  fn bundle(&mut self) -> PortBundle<'_> {
    PortBundle {
      github: &mut *self.github,
      orca: &mut *self.orca,
      git: &mut *self.git,
      host: &mut *self.host,
      notifier: &mut *self.notifier,
    }
  }

  fn rebuild(&self, _config: &ValidatedConfig) -> Result<Option<Self>, ConfigViolation> {
    Ok(None)
  }
}
