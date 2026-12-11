//! 制御ソケットの応答 1 行（`{"v":1,"id":…,"ok":true,"result":{…}}` または `"ok":false,"error":{…}`）。

use serde_json::{Value, json};

use super::{ControlClientError, ControlErrorCode};

const VERSION: u64 = 1;

/// 応答 1 件。`message` は符号から決まる固定の文面だけ（要求の値・設定の生の値・秘密は入れない）。
#[derive(Debug, Clone, PartialEq)]
pub struct ControlResponse {
  /// 要求の相関 ID（読めなかったときは `None`）。
  pub id: Option<String>,
  /// 結果。
  pub outcome: Result<Value, ControlErrorCode>,
}

impl ControlResponse {
  /// 成功の応答。
  pub const fn ok(id: String, result: Value) -> Self {
    Self { id: Some(id), outcome: Ok(result) }
  }

  /// 失敗の応答。
  pub const fn error(id: Option<String>, code: ControlErrorCode) -> Self {
    Self { id, outcome: Err(code) }
  }

  /// 1 行（改行なし）にエンコードする。
  pub fn encode(&self) -> String {
    match &self.outcome {
      | Ok(result) => json!({ "v": VERSION, "id": self.id, "ok": true, "result": result }).to_string(),
      | Err(code) => json!({
        "v": VERSION,
        "id": self.id,
        "ok": false,
        "error": { "code": code.as_str(), "message": message(*code) },
      })
      .to_string(),
    }
  }

  /// 1 行をデコードする（クライアント側）。`v` が 1 でなければ版ずれ、形が崩れていれば破損。
  pub fn decode(line: &[u8]) -> Result<Self, ControlClientError> {
    let Ok(Value::Object(top)) = serde_json::from_slice::<Value>(line) else {
      return Err(ControlClientError::Malformed);
    };
    if top.get("v").and_then(Value::as_u64) != Some(VERSION) {
      return Err(ControlClientError::VersionMismatch);
    }
    let id = match top.get("id") {
      | Some(Value::String(id)) => Some(id.clone()),
      | Some(Value::Null) | None => None,
      | Some(_) => return Err(ControlClientError::Malformed),
    };
    let outcome = match (top.get("ok").and_then(Value::as_bool), top.get("result"), top.get("error")) {
      | (Some(true), Some(result), None) => Ok(result.clone()),
      | (Some(false), None, Some(error)) => {
        let code = error.get("code").and_then(Value::as_str).and_then(ControlErrorCode::parse);
        Err(code.ok_or(ControlClientError::VersionMismatch)?)
      },
      | _ => return Err(ControlClientError::Malformed),
    };
    Ok(Self { id, outcome })
  }
}

/// 符号ごとの固定の文面。
fn message(code: ControlErrorCode) -> &'static str {
  match code {
    | ControlErrorCode::Domain(_) => "the request was rejected by the scheduler",
    | ControlErrorCode::UnsupportedVersion => "only protocol version 1 is supported",
    | ControlErrorCode::MalformedRequest => "the request is not a valid control request",
    | ControlErrorCode::UnknownCommand => "the command is not known to this daemon",
    | ControlErrorCode::ConfigInvalid => "the configuration file failed validation; the active configuration is kept",
    | ControlErrorCode::RestartRequired => "the configuration change requires a daemon restart",
    | ControlErrorCode::Busy => "the daemon is busy; retry later",
    | ControlErrorCode::Timeout => "the daemon did not answer in time",
    | ControlErrorCode::ShuttingDown => "the daemon is shutting down",
    | ControlErrorCode::DryRun => "a dry-run daemon does not change state",
    | ControlErrorCode::Internal => "the daemon failed to commit the request",
  }
}
