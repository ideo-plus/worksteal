//! 実バイナリ `worksteal` の E2E（デーモンを子プロセスで起こす）。共通部品を共有するため 1 つの試験バイナリにまとめる。

mod control_exit_codes;
mod events_command;
mod launchd_plist_lint;
mod operator_commands;
mod rev46_006_orca_run_changed;
mod rev47_001_acknowledge_orca_run;
mod sc_026_dry_run_has_no_side_effects;
mod sc_027_pause_resume;
mod sc_034_no_secret_exposure;
mod sc_047_048_planning_daemons;
mod support;
mod wal_preservation;
