//! ビルド元のコミット（`git rev-parse --short=12 HEAD`）を `WORKSTEAL_BUILD_COMMIT` として埋め込む。git の外
//! （crates.io の展開物など）や、見つかった HEAD がこのパッケージを含まないときは埋め込まず、`--version` は
//! バージョンだけを出す。

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
  let output = Command::new("git").args(args).output().ok()?;
  let text = String::from_utf8(output.stdout).ok()?;
  let text = text.trim();
  (output.status.success() && !text.is_empty()).then(|| text.to_string())
}

fn main() {
  println!("cargo:rerun-if-env-changed=WORKSTEAL_BUILD_COMMIT");
  // 埋め込むかどうかの判定より先に監視を登録する（追跡外から追跡へ移った後のビルドでも作り直すため）。
  for watched in ["HEAD", "index", "refs/heads", "packed-refs"] {
    if let Some(path) = git(&["rev-parse", "--git-path", watched]) {
      println!("cargo:rerun-if-changed={path}");
    }
  }
  // 別のリポジトリの中に展開したソースでは、見つかった HEAD がこのパッケージのものとは限らない。
  if git(&["ls-files", "--error-unmatch", "build.rs"]).is_none() {
    return;
  }
  // `HEAD:./` は作業ディレクトリ（パッケージの直下）からの相対で引く。`ls-files` の出力は非 ASCII のパスを引用して返す
  // ので、そのまま渡さない。
  if git(&["cat-file", "-t", "HEAD:./build.rs"]).is_none() {
    return;
  }
  let Some(commit) = git(&["rev-parse", "--short=12", "HEAD"]) else { return };
  println!("cargo:rustc-env=WORKSTEAL_BUILD_COMMIT={commit}");
}
