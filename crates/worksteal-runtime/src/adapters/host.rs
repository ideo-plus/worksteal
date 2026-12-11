//! ホスト資源の実アダプタ。段 3d-2 がこのモジュールの中だけを実装する。

mod heavy_queue_status_text;
mod heavy_queue_ticket;
mod host_budget_monitor;
mod sysctl_parser;
mod worktree_process_probe;

pub use heavy_queue_status_text::parse_status_text;
pub use heavy_queue_ticket::HeavyQueueTicket;
pub use host_budget_monitor::HostBudgetMonitor;
pub use sysctl_parser::parse_kern_num_files;
pub(crate) use worktree_process_probe::{probe_worktree_processes, probe_worktree_processes_many};
