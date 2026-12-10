//! テスト用の YAML 組み立て器・環境変数フェイク・設計書サンプルの抽出。

use std::collections::BTreeSet;

use proptest::test_runner::Config as ProptestConfig;
use worksteal_runtime::{ConfigErrorCode, ConfigReport, EnvLookup, EnvVarName, ValidatedConfig};

/// 設定済みとみなす環境変数名の集合。
pub struct FakeEnv(BTreeSet<String>);

impl FakeEnv {
  pub fn with(names: &[&str]) -> Self {
    Self(names.iter().map(|n| (*n).to_string()).collect())
  }

  pub fn standard() -> Self {
    Self::with(&["WORKSTEAL_WEBHOOK_SECRET", "WORKSTEAL_GH_TOKEN"])
  }
}

impl EnvLookup for FakeEnv {
  fn is_set(&self, name: &EnvVarName) -> bool {
    self.0.contains(name.as_str())
  }
}

/// ドット区切りパスと生の YAML 値の並び。入れ子の写像としてブロック形式で出力する。
#[derive(Debug, Clone, Default)]
pub struct Doc(Vec<(String, String)>);

impl Doc {
  pub fn set(mut self, path: &str, raw: &str) -> Self {
    match self.0.iter_mut().find(|(p, _)| p == path) {
      | Some(entry) => entry.1 = raw.to_string(),
      | None => self.0.push((path.to_string(), raw.to_string())),
    }
    self
  }

  pub fn remove(mut self, path: &str) -> Self {
    self.0.retain(|(p, _)| p != path);
    self
  }

  fn emit(&self, indent: usize, out: &mut String) {
    let mut heads: Vec<&str> = Vec::new();
    for (path, _) in &self.0 {
      let head = path.split('.').next().unwrap_or(path);
      if !heads.contains(&head) {
        heads.push(head);
      }
    }
    let pad = " ".repeat(indent);
    for head in heads {
      if let Some((_, raw)) = self.0.iter().find(|(p, _)| p == head) {
        out.push_str(&format!("{pad}{head}: {raw}\n"));
        continue;
      }
      let prefix = format!("{head}.");
      let child =
        Doc(self.0.iter().filter_map(|(p, v)| Some((p.strip_prefix(&prefix)?.to_string(), v.clone()))).collect());
      out.push_str(&format!("{pad}{head}:\n"));
      child.emit(indent + 2, out);
    }
  }
}

/// ルートの節とリポジトリ列からなる設定文書。
#[derive(Debug, Clone)]
pub struct ConfigDoc {
  pub top: Doc,
  pub repos: Vec<Doc>,
}

impl ConfigDoc {
  pub fn valid(repo_count: usize) -> Self {
    let top = Doc::default()
      .set("schema_version", "1")
      .set("daemon.work_dir", "/var/lib/worksteal")
      .set("storage.sqlite_path", "/var/lib/worksteal/state.sqlite3")
      .set("webhook.secret_env", "WORKSTEAL_WEBHOOK_SECRET");
    Self { top, repos: (0..repo_count).map(repo).collect() }
  }

  pub fn top(mut self, path: &str, raw: &str) -> Self {
    self.top = self.top.set(path, raw);
    self
  }

  pub fn repo(mut self, index: usize, path: &str, raw: &str) -> Self {
    self.repos[index] = self.repos[index].clone().set(path, raw);
    self
  }

  pub fn render(&self) -> String {
    let mut out = String::new();
    self.top.emit(0, &mut out);
    out.push_str("repositories:\n");
    for repo in &self.repos {
      let mut body = String::new();
      repo.emit(4, &mut body);
      out.push_str("  - ");
      out.push_str(&body[4..]);
    }
    out
  }
}

/// `index` 番目の妥当なリポジトリ定義。
pub fn repo(index: usize) -> Doc {
  Doc::default()
    .set("repo", &format!("owner{index}/repo{index}"))
    .set("orca_repo_id", &format!("00000000-0000-4000-8000-{index:012}"))
    .set("local_clone_path", &format!("/srv/repos/repo{index}"))
    .set("lieutenant_bot", "lieutenant")
    .set("max_workers", "2")
    .set("allowed_agents", "[antigravity]")
    .set("allowed_models", "[gemini-4-neon-medium]")
    .set("forbidden_models", "[\"*high*\", \"*xhigh*\"]")
}

pub fn load(yaml: &str) -> Result<ValidatedConfig, ConfigReport> {
  ValidatedConfig::from_yaml(yaml.as_bytes(), &FakeEnv::standard())
}

pub fn rejected(yaml: &str) -> ConfigReport {
  match load(yaml) {
    | Ok(_) => panic!("expected rejection for:\n{yaml}"),
    | Err(report) => report,
  }
}

pub fn assert_rejects(yaml: &str, code: ConfigErrorCode, path: &str) {
  let report = rejected(yaml);
  assert!(report.contains(code, path), "expected {code} at `{path}`, got:\n{report}\nfor:\n{yaml}");
}

/// `docs/design/config-schema.md` の見出し `heading` 直後の YAML ブロックを返す。
pub fn schema_sample(heading: &str) -> String {
  let doc = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/design/config-schema.md"))
    .expect("config-schema.md is readable");
  let after = &doc[doc.find(heading).expect("heading exists")..];
  let body = &after[after.find("```yaml\n").expect("yaml block follows") + "```yaml\n".len()..];
  body[..body.find("```").expect("yaml block closes")].to_string()
}

/// 失敗事例をファイルへ残さない PBT 設定。
pub fn pbt(cases: u32) -> ProptestConfig {
  ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() }
}
