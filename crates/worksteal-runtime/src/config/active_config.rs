//! 稼働中の有効設定。再読込は全検査に合格したときだけ原子的に差し替える。

use super::{ConfigReport, EnvLookup, ReloadPlan, ValidatedConfig};

/// 現行の有効設定の保持者。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveConfig {
  current: ValidatedConfig,
}

impl ActiveConfig {
  /// 起動時に検証済みの設定で開始する。
  pub const fn new(initial: ValidatedConfig) -> Self {
    Self { current: initial }
  }

  /// 現行の有効設定を返す。
  pub const fn current(&self) -> &ValidatedConfig {
    &self.current
  }

  /// 新しい YAML を起動時と同じパイプラインで検証し、`ReloadPlan` の違反がなければ差し替える。
  ///
  /// `Err` のときは現行設定を一切変更しない。`busy_count` はリポジトリ名から現行 `Busy` 数を返す。
  pub fn try_reload(
    &mut self,
    input: &[u8],
    env: &dyn EnvLookup,
    busy_count: impl Fn(&str) -> u16,
  ) -> Result<ReloadPlan, ConfigReport> {
    let next = ValidatedConfig::from_yaml(input, env)?;
    let plan = ReloadPlan::between(&self.current, &next);
    let violations = plan.violations(busy_count);
    if !violations.is_empty() {
      return Err(ConfigReport::new(violations));
    }
    self.current = next;
    Ok(plan)
  }
}
