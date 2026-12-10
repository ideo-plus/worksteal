//! `repositories` 配列全体の読み取りと、`repo`・`orca_repo_id`・`local_clone_path` の一意性検査。

use std::collections::HashMap;

use super::mapping_reader::MappingReader;
use super::repository_settings::RepositoryIdentity;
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
  let (identities, parsed): (Vec<RepositoryIdentity>, Vec<Option<RepositorySettings>>) =
    items.iter().enumerate().map(|(i, item)| RepositorySettings::read(ctx, item, path.index(i))).unzip();
  let unique = [
    check_unique(ctx, &identities, "repo", ConfigErrorCode::DuplicateRepo, |id| id.repo.as_deref()),
    check_unique(ctx, &identities, "orca_repo_id", ConfigErrorCode::DuplicateOrcaRepoId, |id| {
      id.orca_repo_id.as_deref()
    }),
    check_unique(ctx, &identities, "local_clone_path", ConfigErrorCode::DuplicateClonePath, |id| {
      id.clone_path.as_deref()
    }),
  ];
  let repos: Vec<RepositorySettings> = parsed.into_iter().collect::<Option<_>>()?;
  unique.iter().all(|ok| *ok).then_some(repos)
}

/// 取得できた識別子どうしで重複を検査する（他のフィールドの違反とは独立に収集する）。
fn check_unique(
  ctx: &mut ValidationContext<'_>,
  identities: &[RepositoryIdentity],
  key: &str,
  code: ConfigErrorCode,
  identity: impl Fn(&RepositoryIdentity) -> Option<&str>,
) -> bool {
  let mut first_seen: HashMap<&str, usize> = HashMap::new();
  let mut unique = true;
  for (i, entry) in identities.iter().enumerate() {
    let Some(id) = identity(entry) else { continue };
    if let Some(first) = first_seen.get(id) {
      unique = false;
      let path = super::FieldPath::root().key("repositories").index(i).key(key);
      ctx.reject(code, path, format!("`{id}` duplicates repositories[{first}].{key}"));
    } else {
      first_seen.insert(id, i);
    }
  }
  unique
}

/// ファイルシステムに触れず字句的にパスを正規化する（重複 `/`・`.`・末尾 `/` を畳む）。
///
/// `fold_parents` が真なら `..` も畳み、絶対パスで根より上を指す `..` は捨てる（POSIX の解決と同じ）。
/// 一意性検査は真で使う。シンボリックリンクを越えると `..` の畳み込みは別の実体を指し得るので、
/// `config_hash` と再読込差分には偽（`..` を残す保守的な形）を使う。
pub(crate) fn normalize_path(raw: &str, fold_parents: bool) -> String {
  let absolute = raw.starts_with('/');
  let mut parts: Vec<&str> = Vec::new();
  for part in raw.split('/') {
    match part {
      | "" | "." => {},
      | ".." if fold_parents && parts.last().is_some_and(|last| *last != "..") => {
        parts.pop();
      },
      | ".." if fold_parents && absolute => {},
      | other => parts.push(other),
    }
  }
  let joined = parts.join("/");
  if absolute { format!("/{joined}") } else { joined }
}

#[cfg(test)]
mod tests {
  use super::normalize_path;

  #[test]
  fn normalizes_paths_lexically() {
    assert_eq!(normalize_path("/srv//repos/./a/", true), "/srv/repos/a");
    assert_eq!(normalize_path("/srv/repos/b/../a", true), "/srv/repos/a");
    assert_eq!(normalize_path("rel/../../x", true), "../x");
    assert_eq!(normalize_path("/../srv/repos/a", true), "/srv/repos/a");
    assert_eq!(normalize_path("/a/../..", true), "/");
    assert_eq!(normalize_path("/srv//link/./../p/", false), "/srv/link/../p");
  }
}
