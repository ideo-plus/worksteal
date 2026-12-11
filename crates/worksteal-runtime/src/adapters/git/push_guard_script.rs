//! worksteal の pre-push 防護スクリプト（削除・非 fast-forward を止め、エポックを `verify-epoch` で確かめる）。

use std::path::Path;

use worksteal_domain::FencingEpoch;

use crate::{PortError, PortErrorKind, RepoId, TaskUlid};

const TEMPLATE: &str = r#"#!/bin/sh
# worksteal pre-push guard (generated). Do not edit.
zero=0000000000000000000000000000000000000000
while read local_ref local_sha remote_ref remote_sha; do
  if [ "$local_sha" = "$zero" ]; then
    echo "worksteal: remote ref deletion is not allowed" >&2
    exit 1
  fi
  if [ "$remote_sha" != "$zero" ] && ! git merge-base --is-ancestor "$remote_sha" "$local_sha" 2>/dev/null; then
    echo "worksteal: non-fast-forward update is not allowed" >&2
    exit 1
  fi
done
exec '{WORKSTEAL_BIN}' verify-epoch --repo '{REPO}' --task '{TASK_ULID}' --epoch '{EPOCH}'
"#;

/// 防護スクリプトを作る。`worksteal_bin` は UTF-8 の絶対パスで、`'`・改行・NUL を含まないことを確かめる。
/// `RepoId`・`TaskUlid`・`FencingEpoch` は型が字面を保証する（`'` を含まない）。
pub fn render_push_guard(
  worksteal_bin: &Path,
  repo: &RepoId,
  task: &TaskUlid,
  epoch: FencingEpoch,
) -> Result<String, PortError> {
  let bin =
    worksteal_bin.to_str().filter(|text| worksteal_bin.is_absolute() && !text.contains(['\'', '\n', '\r', '\0']));
  let Some(bin) = bin else {
    return Err(PortError::new(
      PortErrorKind::Rejected,
      "worksteal binary must be an absolute UTF-8 path without quotes",
    ));
  };
  Ok(
    TEMPLATE
      .replace("{WORKSTEAL_BIN}", bin)
      .replace("{REPO}", repo.as_str())
      .replace("{TASK_ULID}", task.as_str())
      .replace("{EPOCH}", &epoch.get().to_string()),
  )
}

#[cfg(test)]
mod tests {
  use std::path::Path;

  use worksteal_domain::FencingEpoch;

  use super::render_push_guard;
  use crate::{RepoId, TaskUlid};

  fn render(bin: &str) -> Result<String, crate::PortError> {
    let repo = RepoId::parse("o/r").expect("repo");
    let task = TaskUlid::parse("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("ulid");
    render_push_guard(Path::new(bin), &repo, &task, FencingEpoch::new(7).expect("epoch"))
  }

  #[test]
  fn embeds_validated_values_in_the_exec_line() {
    let script = render("/opt/ws/bin/worksteal").expect("script");
    assert!(script.starts_with("#!/bin/sh\n"));
    assert!(script.ends_with(
      "exec '/opt/ws/bin/worksteal' verify-epoch --repo 'o/r' --task '01ARZ3NDEKTSV4RRFFQ69G5FAV' --epoch '7'\n"
    ));
    assert!(!script.contains('{'));
  }

  #[test]
  fn rejects_binaries_that_could_break_out_of_quotes() {
    for bad in ["worksteal", "/opt/it's/worksteal", "/opt/a\nb", "./worksteal"] {
      assert!(render(bad).is_err(), "{bad:?}");
    }
  }
}
