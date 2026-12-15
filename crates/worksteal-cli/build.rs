//! ビルド元のコミット（`git rev-parse --short=12 HEAD`）を `WORKSTEAL_BUILD_COMMIT` として埋め込む。git の外
//! （crates.io の展開物など）では埋め込まず、`--version` はバージョンだけを出す。

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
  let output = Command::new("git").args(args).output().ok()?;
  let text = String::from_utf8(output.stdout).ok()?;
  let text = text.trim();
  (output.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn main() {
  println!("cargo:rerun-if-env-changed=WORKSTEAL_BUILD_COMMIT");
  let Some(commit) = git(&["rev-parse", "--short=12", "HEAD"]) else { return };
  for watched in ["HEAD", "packed-refs"] {
    if let Some(path) = git(&["rev-parse", "--git-path", watched]) {
      println!("cargo:rerun-if-changed={path}");
    }
  }
  let branch_ref = git(&["symbolic-ref", "-q", "HEAD"]).and_then(|name| git(&["rev-parse", "--git-path", &name]));
  if let Some(path) = branch_ref.filter(|path| Path::new(path).exists()) {
    println!("cargo:rerun-if-changed={path}");
  }
  let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some();
  let suffix = if dirty { "-dirty" } else { "" };
  println!("cargo:rustc-env=WORKSTEAL_BUILD_COMMIT={commit}{suffix}");
}
