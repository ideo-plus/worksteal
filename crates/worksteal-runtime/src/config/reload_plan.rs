//! 現行設定と新設定の差分から、ホット再読込・再起動必須・Busy 照合候補を分類する。
//!
//! §3.2 に列挙されたホット再読込可能フィールド以外の変更は、安全側で再起動必須とする。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::{ConfigErrorCode, ConfigViolation, FieldPath, MaxWorkersChange, ValidatedConfig};

const HOT_SECTIONS: &[&str] = &["global_limits", "polling"];
const HOT_DAEMON_FIELDS: &[&str] = &["daemon.log_level", "daemon.tick_interval_sec"];
const HOT_REPOSITORY_FIELDS: &[&str] = &[
  "max_workers",
  "allowed_agents",
  "allowed_models",
  "forbidden_models",
  "heartbeat",
  "retry",
  "stale_pr_threshold_sec",
  "issue_close_verify_grace_sec",
  "worktree",
  "priority",
  "escalation",
];
const REPOSITORIES_PREFIX: &str = "repositories[";

/// 原子的再読込の計画。`violations` が空のときだけ新設定へ差し替えてよい。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReloadPlan {
  hot_reload: Vec<FieldPath>,
  restart_required: Vec<FieldPath>,
  max_workers_changes: Vec<MaxWorkersChange>,
  added_repositories: Vec<String>,
  removed_repositories: Vec<String>,
}

impl ReloadPlan {
  /// `current` から `next` への差分を分類する。リポジトリは `repo` 名で対応付ける。
  pub fn between(current: &ValidatedConfig, next: &ValidatedConfig) -> Self {
    let mut plan = Self::default();
    let (old_global, old_repos) = split_entries(current);
    let (new_global, new_repos) = split_entries(next);
    for path in changed_keys(&old_global, &new_global) {
      plan.classify(FieldPath::root().key(path), is_hot_global(path));
    }
    let old_index: HashMap<&str, usize> =
      current.repositories().iter().enumerate().map(|(i, repo)| (repo.repo.as_str(), i)).collect();
    for (j, repo) in next.repositories().iter().enumerate() {
      let Some(&i) = old_index.get(repo.repo.as_str()) else {
        plan.added_repositories.push(repo.repo.clone());
        continue;
      };
      let base = FieldPath::root().key("repositories").index(j);
      for rest in changed_keys(&old_repos[i], &new_repos[j]) {
        plan.classify(base.key(rest), HOT_REPOSITORY_FIELDS.contains(&first_segment(rest)));
      }
      let previous = current.repositories()[i].max_workers;
      if previous != repo.max_workers {
        let path = base.key("max_workers");
        let change = MaxWorkersChange { repo: repo.repo.clone(), path, current: previous, requested: repo.max_workers };
        plan.max_workers_changes.push(change);
      }
    }
    let kept: BTreeSet<&str> = next.repositories().iter().map(|repo| repo.repo.as_str()).collect();
    plan.removed_repositories = current
      .repositories()
      .iter()
      .filter(|repo| !kept.contains(repo.repo.as_str()))
      .map(|repo| repo.repo.clone())
      .collect();
    plan
  }

  fn classify(&mut self, path: FieldPath, hot: bool) {
    if hot { self.hot_reload.push(path) } else { self.restart_required.push(path) }
  }

  /// 現行 `Busy` 数を `busy_count(repo)` で受け取り、再読込を拒否すべき違反をすべて返す。
  pub fn violations(&self, busy_count: impl Fn(&str) -> u16) -> Vec<ConfigViolation> {
    let mut violations: Vec<ConfigViolation> = self
      .restart_required
      .iter()
      .map(|path| {
        let message = format!("changing `{path}` requires a daemon restart");
        ConfigViolation::new(ConfigErrorCode::RestartRequired, path.clone(), message)
      })
      .collect();
    for repo in &self.removed_repositories {
      let busy = busy_count(repo);
      if busy > 0 {
        let message = format!("repository `{repo}` still has {busy} busy worker(s)");
        violations.push(ConfigViolation::new(
          ConfigErrorCode::RepoRemovalBusy,
          FieldPath::root().key("repositories"),
          message,
        ));
      }
    }
    for change in &self.max_workers_changes {
      let busy = busy_count(&change.repo);
      if change.requested.get() < busy {
        let message =
          format!("max_workers {} is below the {busy} busy worker(s) of `{}`", change.requested.get(), change.repo);
        violations.push(ConfigViolation::new(ConfigErrorCode::ShrinkBelowBusy, change.path.clone(), message));
      }
    }
    violations
  }

  /// ホット再読込で反映するフィールドを返す。
  pub fn hot_reload(&self) -> &[FieldPath] {
    &self.hot_reload
  }

  /// 変更に再起動が必要なフィールドを返す。
  pub fn restart_required(&self) -> &[FieldPath] {
    &self.restart_required
  }

  /// `max_workers` の変更（縮小候補を含む）を返す。
  pub fn max_workers_changes(&self) -> &[MaxWorkersChange] {
    &self.max_workers_changes
  }

  /// 新規追加されるリポジトリ名を返す。
  pub fn added_repositories(&self) -> &[String] {
    &self.added_repositories
  }

  /// 削除されるリポジトリ名（`CFG_REPO_REMOVAL_BUSY` の判定対象）を返す。
  pub fn removed_repositories(&self) -> &[String] {
    &self.removed_repositories
  }
}

type Entries<'a> = BTreeMap<&'a str, &'a str>;

fn split_entries(config: &ValidatedConfig) -> (Entries<'_>, Vec<Entries<'_>>) {
  let mut global = Entries::new();
  let mut repos = vec![Entries::new(); config.repositories().len()];
  for (path, value) in config.canonical_entries() {
    match repository_entry(path) {
      | Some((index, rest)) if index < repos.len() => {
        repos[index].insert(rest, value.as_str());
      },
      | _ => {
        global.insert(path.as_str(), value.as_str());
      },
    }
  }
  (global, repos)
}

fn repository_entry(path: &str) -> Option<(usize, &str)> {
  let rest = path.strip_prefix(REPOSITORIES_PREFIX)?;
  let (index, rest) = rest.split_once("].")?;
  Some((index.parse().ok()?, rest))
}

fn changed_keys<'a>(old: &Entries<'a>, new: &Entries<'a>) -> Vec<&'a str> {
  let keys: BTreeSet<&'a str> = old.keys().chain(new.keys()).copied().collect();
  keys.into_iter().filter(|key| old.get(key) != new.get(key)).collect()
}

fn first_segment(path: &str) -> &str {
  path.split(['.', '[']).next().unwrap_or(path)
}

fn is_hot_global(path: &str) -> bool {
  HOT_SECTIONS.contains(&first_segment(path)) || HOT_DAEMON_FIELDS.contains(&path)
}
