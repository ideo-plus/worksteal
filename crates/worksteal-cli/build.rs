//! ビルド元のコミット（`git rev-parse --short=12 HEAD`）を `WORKSTEAL_BUILD_COMMIT` として埋め込む。git の外
//! （crates.io の展開物など）では埋め込まず、`--version` はバージョンだけを出す。

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
  let output = Command::new("git").args(args).output().ok()?;
  let text = String::from_utf8(output.stdout).ok()?;
  let text = text.trim();
  (output.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn main() {
  println!("cargo:rerun-if-env-changed=WORKSTEAL_BUILD_COMMIT");
  // 別のリポジトリの中に展開したソースでは、見つかった HEAD がこのパッケージのものとは限らない。
  if git(&["ls-files", "--full-name", "--error-unmatch", "build.rs"]).is_none() {
    return;
  }
  let Some(commit) = git(&["rev-parse", "--short=12", "HEAD"]) else { return };
  // HEAD の付け替え・枝の前進（新しく作られる loose ref を含む）・packed-refs の書き換えで作り直す。
  for watched in ["HEAD", "refs/heads", "packed-refs"] {
    if let Some(path) = git(&["rev-parse", "--git-path", watched]) {
      println!("cargo:rerun-if-changed={path}");
    }
  }
  println!("cargo:rustc-env=WORKSTEAL_BUILD_COMMIT={commit}");
}
