//! `orca repo list --json` から `orca_repo_id` → 表示名の写像（`claude-start-gate --repo` に渡す名前）。

use std::collections::BTreeMap;

use serde_json::Value;

use super::OrcaCaller;
use crate::{PortError, PortErrorKind};

/// `orca_repo_id` から Orca のリポジトリ表示名への写像。
/// 表示名が空・`-` で始まる・制御文字を含むものは載せない（そのリポジトリのゲートは `GateFailed` になる）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoDisplayNames(BTreeMap<String, String>);

impl RepoDisplayNames {
  /// 空の写像（`const fn` 初期化用）。
  pub(crate) const fn empty() -> Self {
    Self(BTreeMap::new())
  }

  /// `repo list` の `result`（`{"repos": [{"id", "displayName"}, …]}`）を解析する。
  pub fn parse(result: &Value) -> Result<Self, PortError> {
    let Some(repos) = result.get("repos").and_then(Value::as_array) else {
      return Err(PortError::new(PortErrorKind::Malformed, "orca repo list: missing repos[]"));
    };
    let names = repos
      .iter()
      .filter_map(|repo| Some((repo.get("id")?.as_str()?, repo.get("displayName")?.as_str()?)))
      .filter(|(_, name)| is_safe_name(name))
      .map(|(id, name)| (id.to_string(), name.to_string()))
      .collect();
    Ok(Self(names))
  }

  /// `orca repo list --json` を呼んで写像を作る。
  pub fn load(caller: &OrcaCaller) -> Result<Self, PortError> {
    Self::parse(&caller.repo_list()?)
  }

  /// 表示名を引く。未登録なら `None`。
  pub fn display_name(&self, orca_repo_id: &str) -> Option<&str> {
    self.0.get(orca_repo_id).map(String::as_str)
  }
}

fn is_safe_name(name: &str) -> bool {
  !name.is_empty() && !name.starts_with('-') && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
  use serde_json::json;

  use super::RepoDisplayNames;

  #[test]
  fn maps_ids_to_safe_display_names_only() {
    let result = json!({"repos": [
      {"id": "f5a3563f", "displayName": "worksteal", "path": "/x"},
      {"id": "bad1", "displayName": "-rm"},
      {"id": "bad2", "displayName": "a\nb"},
      {"id": "bad3"},
    ]});
    let names = RepoDisplayNames::parse(&result).expect("repos");
    assert_eq!(names.display_name("f5a3563f"), Some("worksteal"));
    for id in ["bad1", "bad2", "bad3", "missing"] {
      assert_eq!(names.display_name(id), None, "{id}");
    }
    assert!(RepoDisplayNames::parse(&json!({"items": []})).is_err());
  }
}
