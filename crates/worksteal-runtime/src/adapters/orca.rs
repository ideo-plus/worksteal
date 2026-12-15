//! Orca CLI の実アダプタ。段 3d-2 がこのモジュールの中だけを実装する。

mod gate_denial_text;
mod orca_caller;
mod orca_cli_adapter;
mod orca_status_reader;
mod repo_display_name;
mod start_gate_client;
mod worker_status_mapping;

pub use gate_denial_text::classify_gate_denial;
pub use orca_caller::OrcaCaller;
pub(crate) use orca_caller::OrcaVerb;
pub use orca_cli_adapter::OrcaCliAdapter;
pub use orca_status_reader::OrcaStatusReader;
pub use repo_display_name::RepoDisplayNames;
pub use start_gate_client::StartGateClient;
pub use worker_status_mapping::map_worker_show;
