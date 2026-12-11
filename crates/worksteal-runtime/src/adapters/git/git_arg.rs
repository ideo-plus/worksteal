//! `git` の引数の型付きビルダー。履歴を書き換える push・取得（fetch）・削除の変種を持たない。

use std::ffi::OsString;
use std::path::PathBuf;

use crate::{PortError, PortErrorKind};

/// worksteal が実行する `git` の部分コマンド。呼び出し側は `--no-optional-locks -C <dir>` を前に付ける。
/// 外部由来の文字列（ブランチ名・参照名）は `--end-of-options` か `--` の後に置き、オプションと解釈させない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GitArg {
  /// `status --porcelain=v2 --branch --untracked-files=all --ignore-submodules=none`。
  Status,
  /// 進行中の操作の印の絶対パス（`rev-parse --path-format=absolute --git-path …`）。
  OperationMarkerPaths,
  /// `stash list --format=%gd%x09%H%x09%gs`。
  StashList,
  /// どのリモート追跡ブランチからも辿れないコミットの数（`rev-list --count HEAD --not --remotes`）。
  UnpushedCommitCount,
  /// 参照が存在するか（`rev-parse --verify --quiet --end-of-options <ref>`）。
  VerifyRef(String),
  /// リモートにだけあるコミットの数（`rev-list --count --end-of-options HEAD..<ref>`）。
  RemoteOnlyCount(String),
  /// HEAD にだけあるコミットの数（`rev-list --count --end-of-options <ref>..HEAD`）。
  LocalOnlyCount(String),
  /// 作業ツリーの最上位の絶対パス（`rev-parse --path-format=absolute --show-toplevel`）。
  Toplevel,
  /// Git の共通ディレクトリの絶対パス（`rev-parse --path-format=absolute --git-common-dir`）。
  CommonDir,
  /// Git が使うフックの置き場（`rev-parse --path-format=absolute --git-path hooks`、`core.hooksPath` を反映する）。
  HooksDir,
  /// 共有設定の `core.worktree`（`config --local --get core.worktree`）。
  SharedCoreWorktree,
  /// 共有設定の `core.bare`（`config --local --type=bool --get core.bare`）。
  SharedCoreBare,
  /// `worktree list --porcelain`。
  WorktreeList,
  /// ローカルブランチの完全な参照名（`for-each-ref --format=%(refname) refs/heads/`）。
  LocalBranches,
  /// 新しいブランチで作業ツリーを足す（`worktree add [--track] -b <branch> -- <path> <start>`）。
  WorktreeAddNewBranch {
    /// 作業ツリーのパス。
    path: PathBuf,
    /// 作るブランチ。
    branch: String,
    /// 起点の参照。
    start: String,
    /// 起点を upstream に設定するか（利用者の `branch.autoSetupMerge` に左右されないよう明示する）。
    track: bool,
  },
  /// 既存のブランチで作業ツリーを足す（`worktree add -- <path> <branch>`）。
  WorktreeAddExistingBranch {
    /// 作業ツリーのパス。
    path: PathBuf,
    /// 既存のブランチ。
    branch: String,
  },
  /// 作業ツリー単位の設定を有効にする（`config extensions.worktreeConfig true`）。
  EnableWorktreeConfig,
  /// この作業ツリーだけのフックの置き場（`config --worktree core.hooksPath <dir>`）。
  SetWorktreeHooksPath(PathBuf),
}

impl GitArg {
  /// 引数列を作る。
  pub fn argv(&self) -> Vec<OsString> {
    let words = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
    match self {
      | Self::OperationMarkerPaths => {
        let mut argv = words(&["rev-parse", "--path-format=absolute"]);
        for marker in super::OperationMarkers::GIT_PATHS {
          argv.extend([OsString::from("--git-path"), OsString::from(marker)]);
        }
        argv
      },
      | Self::VerifyRef(name) => {
        [words(&["rev-parse", "--verify", "--quiet", "--end-of-options"]), words(&[name])].concat()
      },
      | Self::RemoteOnlyCount(name) => {
        [words(&["rev-list", "--count", "--end-of-options"]), vec![OsString::from(format!("HEAD..{name}"))]].concat()
      },
      | Self::LocalOnlyCount(name) => {
        [words(&["rev-list", "--count", "--end-of-options"]), vec![OsString::from(format!("{name}..HEAD"))]].concat()
      },
      | Self::WorktreeAddNewBranch { path, branch, start, track } => {
        let track: &[&str] = if *track { &["--track"] } else { &[] };
        let mut argv = [words(&["worktree", "add"]), words(track), words(&["-b", branch, "--"])].concat();
        argv.extend([path.clone().into_os_string(), OsString::from(start)]);
        argv
      },
      | Self::WorktreeAddExistingBranch { path, branch } => {
        let mut argv = words(&["worktree", "add", "--"]);
        argv.extend([path.clone().into_os_string(), OsString::from(branch)]);
        argv
      },
      | Self::SetWorktreeHooksPath(dir) => {
        let mut argv = words(&["config", "--worktree", "core.hooksPath"]);
        argv.push(dir.clone().into_os_string());
        argv
      },
      | _ => words(self.fixed_words()),
    }
  }

  /// 引数が固定の部分コマンドの引数列（値を埋め込む変種は空）。
  fn fixed_words(&self) -> &'static [&'static str] {
    match self {
      | Self::Status => &["status", "--porcelain=v2", "--branch", "--untracked-files=all", "--ignore-submodules=none"],
      | Self::StashList => &["stash", "list", "--format=%gd%x09%H%x09%gs"],
      | Self::UnpushedCommitCount => &["rev-list", "--count", "HEAD", "--not", "--remotes"],
      | Self::Toplevel => &["rev-parse", "--path-format=absolute", "--show-toplevel"],
      | Self::CommonDir => &["rev-parse", "--path-format=absolute", "--git-common-dir"],
      | Self::HooksDir => &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
      | Self::SharedCoreWorktree => &["config", "--local", "--get", "core.worktree"],
      | Self::SharedCoreBare => &["config", "--local", "--type=bool", "--get", "core.bare"],
      | Self::WorktreeList => &["worktree", "list", "--porcelain"],
      | Self::LocalBranches => &["for-each-ref", "--format=%(refname)", "refs/heads/"],
      | Self::EnableWorktreeConfig => &["config", "extensions.worktreeConfig", "true"],
      | _ => &[],
    }
  }

  /// `git check-ref-format --branch` 相当の検証。先頭の `-`・`/`・`.`、`..`・`@{`・`//`、
  /// 空白・ASCII の制御文字・NUL・`~^:?*[\`、末尾の `/`・`.`・`.lock`、単独の `@`、`.` で始まる成分を拒否する。
  /// ASCII 以外の UTF-8 は Git と同じく許す。
  pub fn validate_branch_name(name: &str) -> Result<(), PortError> {
    let bad_byte = |b: u8| b.is_ascii_control() || b == b' ' || b"~^:?*[\\".contains(&b);
    let bad_component = |c: &str| c.is_empty() || c.starts_with('.') || c.ends_with(".lock");
    let valid = !name.is_empty()
      && name != "@"
      && !name.starts_with('-')
      && !name.ends_with('.')
      && !name.contains("..")
      && !name.contains("@{")
      && !name.bytes().any(bad_byte)
      && !name.split('/').any(bad_component);
    if valid { Ok(()) } else { Err(PortError::new(PortErrorKind::Malformed, "invalid branch name")) }
  }
}

#[cfg(test)]
mod tests {
  use super::GitArg;

  #[test]
  fn branch_names_follow_check_ref_format() {
    for good in ["main", "feature/x", "ws-steal-q69g5fav-e3", "a.b", "a@b", "\u{e9}", "作業"] {
      assert!(GitArg::validate_branch_name(good).is_ok(), "{good:?}");
    }
    for bad in [
      "",
      "-x",
      "--upload-pack=x",
      "a..b",
      "a b",
      "a\tb",
      "a\0b",
      "a~1",
      "a^",
      "a:b",
      "a?",
      "a*",
      "a[",
      "a\\b",
      "/a",
      "a/",
      "a//b",
      ".a",
      "a/.b",
      "a.lock",
      "a/b.lock",
      "a.",
      "@",
      "a@{1}",
      "a\u{7f}",
    ] {
      assert!(GitArg::validate_branch_name(bad).is_err(), "{bad:?}");
    }
  }

  #[test]
  fn external_strings_follow_an_option_terminator() {
    let argv = GitArg::VerifyRef("refs/remotes/origin/x".to_string()).argv();
    let end = argv.iter().position(|a| a == "--end-of-options").expect("terminator");
    assert_eq!(argv.get(end + 1).map(|a| a.to_string_lossy().into_owned()).as_deref(), Some("refs/remotes/origin/x"));
    let add = GitArg::WorktreeAddExistingBranch { path: "/w/c".into(), branch: "b".to_string() }.argv();
    assert_eq!(add.iter().position(|a| a == "--"), Some(2));
  }
}
