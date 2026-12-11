//! 1 入力を処理した結果。

use super::{ControlReply, FatalError, PortRequest};

/// ドライバが実行するポート要求、送り手への応答、確定の失敗。
#[derive(Debug, Default)]
pub struct RuntimeOutputs {
  /// ポート要求（dry-run では常に空）。
  pub requests: Vec<PortRequest>,
  /// 応答（入力の処理順）。
  pub replies: Vec<ControlReply>,
  /// 確定に失敗した。ドライバは核を捨ててプロセスを終了し、DB から復元する。
  pub fatal: Option<FatalError>,
}
