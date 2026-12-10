//! `repositories` 配列全体の読み取りと、`repo`・`orca_repo_id`・`local_clone_path` の一意性検査。

use std::collections::HashMap;

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;
use super::yaml_node::YamlNode;
use super::{ConfigErrorCode, RepositorySettings};

/// `repositories` を読み、1 件以上であることと各識別子の一意性を検証する。
pub(crate) fn read_repositories(
  ctx: &mut ValidationContext<'_>,
  root: &MappingReader<'_>,
) -> Option<Vec<RepositorySettings>> {
  let path = root.path("repositories");
  let items = match root.child("repositories") {
    | None => {
      ctx.reject(ConfigErrorCode::MissingField, path, "required field `repositories` is missing");
      return None;
    },
    | Some(YamlNode::Sequence(items)) => items,
    | Some(other) => {
      ctx.reject(ConfigErrorCode::TypeMismatch, path, format!("expected a sequence, found {}", other.kind_name()));
      return None;
    },
  };
  if items.is_empty() {
    ctx.reject(ConfigErrorCode::EmptyCollection, path, "at least one repository is required");
    return None;
  }
  let parsed: Vec<Option<RepositorySettings>> =
    items.iter().enumerate().map(|(i, item)| RepositorySettings::read(ctx, item, path.index(i))).collect();
  let valid: Vec<(usize, &RepositorySettings)> =
    parsed.iter().enumerate().filter_map(|(i, repo)| repo.as_ref().map(|repo| (i, repo))).collect();
  let unique = [
    check_unique(ctx, &valid, "repo", ConfigErrorCode::DuplicateRepo, |r| r.repo.clone()),
    check_unique(ctx, &valid, "orca_repo_id", ConfigErrorCode::DuplicateOrcaRepoId, |r| r.orca_repo_id.clone()),
    check_unique(ctx, &valid, "local_clone_path", ConfigErrorCode::DuplicateClonePath, |r| {
      normalize_path(&r.local_clone_path)
    }),
  ];
  let repos: Vec<RepositorySettings> = parsed.into_iter().collect::<Option<_>>()?;
  unique.iter().all(|ok| *ok).then_some(repos)
}

fn check_unique(
  ctx: &mut ValidationContext<'_>,
  repos: &[(usize, &RepositorySettings)],
  key: &str,
  code: ConfigErrorCode,
  identity: impl Fn(&RepositorySettings) -> String,
) -> bool {
  let mut first_seen: HashMap<String, usize> = HashMap::new();
  let mut unique = true;
  for &(i, repo) in repos {
    let id = identity(repo);
    if let Some(first) = first_seen.get(&id) {
      unique = false;
      let path = super::FieldPath::root().key("repositories").index(i).key(key);
      ctx.reject(code, path, format!("`{id}` duplicates repositories[{first}].{key}"));
    } else {
      first_seen.insert(id, i);
    }
  }
  unique
}

/// ファイルシステムに触れず字句的にパスを正規化する（重複 `/`・`.`・`..`・末尾 `/` を畳む）。
pub(crate) fn normalize_path(raw: &str) -> String {
  let mut parts: Vec<&str> = Vec::new();
  for part in raw.split('/') {
    match part {
      | "" | "." => {},
      | ".." if parts.last().is_some_and(|last| *last != "..") => {
        parts.pop();
      },
      | other => parts.push(other),
    }
  }
  let joined = parts.join("/");
  if raw.starts_with('/') { format!("/{joined}") } else { joined }
}

#[cfg(test)]
mod tests {
  use super::normalize_path;

  #[test]
  fn normalizes_paths_lexically() {
    assert_eq!(normalize_path("/srv//repos/./a/"), "/srv/repos/a");
    assert_eq!(normalize_path("/srv/repos/b/../a"), "/srv/repos/a");
    assert_eq!(normalize_path("rel/../../x"), "../x");
  }
}
