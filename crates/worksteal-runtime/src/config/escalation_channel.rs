//! 担当 Orca Bot への通知経路（`escalation.channel`）。

/// 担当 Orca Bot への通知経路（`escalation.channel`）。
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum EscalationChannel {
  /// Orca のメールで通知する。
  OrcaMail,
  /// 標準出力へ書く。
  Stdout,
}

impl EscalationChannel {
  /// YAML 上の綴りと値の対応表。
  pub(crate) const CHOICES: &[(&str, Self)] = &[("orca-mail", Self::OrcaMail), ("stdout", Self::Stdout)];
}
