//! Git 作業ツリーの実アダプタ。段 3d-2 がこのモジュールの中だけを実装する。

mod child_worktree_layout;
mod git_arg;
mod git_status_parser;
mod git_worktree_adapter;
mod operation_markers;
mod porcelain_summary;
mod push_guard_script;
mod recovery_worktree;
mod remote_divergence;
mod stash_attribution;
mod unpushed_category;
mod worktree_facts;

pub use child_worktree_layout::ChildWorktreeLayout;
pub use git_arg::GitArg;
pub use git_status_parser::parse_porcelain_v2;
pub use git_worktree_adapter::GitWorktreeAdapter;
pub use operation_markers::OperationMarkers;
pub use porcelain_summary::PorcelainSummary;
pub use push_guard_script::render_push_guard;
pub use remote_divergence::RemoteDivergence;
pub use stash_attribution::{attributed_stash_count, checked_out_branches};
pub use unpushed_category::UnpushedCategory;
pub use worktree_facts::WorktreeFacts;
