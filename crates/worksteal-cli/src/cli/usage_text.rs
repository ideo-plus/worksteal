//! 使い方の文面。

/// `--help` で標準出力へ書く文面。
pub(crate) const USAGE: &str = "\
usage: worksteal <subcommand> [options]
       worksteal --help | -h
       worksteal --version | -V

daemon          --config <path> [--observe | --dry-run]
enqueue         --repo <repo> --issues <n>[,<n>...] [--parent-issue <n>] [--priority <tier>]
exclude         --repo <repo> --task <task>
unexclude       --repo <repo> --task <task>
reprioritize    --repo <repo> --task <task> --priority <tier>
complete-task   --repo <repo> --task <task>
recover-task    --repo <repo> --task <task>
pause           [--repo <repo>]
resume          [--repo <repo>]
reload
status          [--repo <repo>] [--json] [--offline --config <path>]
                [--config <path> --observe | --dry-run]
verify-epoch    --repo <repo> --task <task> --epoch <epoch>
report-complete --repo <repo> --task <task> --epoch <epoch>
report-status   --repo <repo> --task <task> --epoch <epoch> [--pr <n>] [--request-action <action>]
validate-config --config <path> [--json] [--production]
doctor          --config <path> [--json]
launchd-plist   --config <path> --binary <abs path> --path <PATH>
                (creates daemon.work_dir and <work_dir>/logs with mode 0700)
acknowledge-orca-run --config <path> [--json]
confirm-not-started  --config <path> --key <idempotency-key> [--dry-run] [--json]
events          --config <path> [--since <id>] [--limit <n>] [--json]

Commands that talk to the daemon find its control socket from --socket <path>,
then WORKSTEAL_SOCKET, then daemon.work_dir of --config <path> (the socket of
the daemon.effects stage: worksteal.sock, worksteal.observe.sock, or
worksteal.dry-run.sock; status --observe or --dry-run picks the stage of a
daemon started with that flag).
<tier>: merge-queue-recovery | stale-pr-recovery | bug-first | normal
<action>: force-push | branch-protection-change | design-approval |
          ci-workflow-change-approval | external-repo-operation
exit codes: 0 success, 1 rejected, 2 configuration error, 3 environment failure, 64 usage error
";

/// 使い方の誤りのときに標準エラーへ書く 1 行。
pub(crate) const HINT: &str = "worksteal: run `worksteal --help` for usage";
