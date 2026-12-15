// -*- mode: Quint; -*-
// Mutant 6: Breaks `issueDisjointnessInv` by registering two active tasks with overlapping linked_issues.

module mutant_issue_disjointness {
  import worksteal as W from "../worksteal"

  action init: bool = W::init

  action buggyEnqueueOverlap(key: W::TaskKey, issues: Set[W::IssueId]): bool = all {
    W::TASK_KEYS.contains(key),
    not(W::tasks.keys().contains(key)),
    {
      val newTask: W::Task = {
        key: key,
        repo: 1,
        linked_issues: issues,
        parent_issue: W::None,
        pr_number: W::None,
        state: W::Queued,
        base_priority: W::Normal,
        override_priority: W::None,
        recovery_tier: W::None,
        excluded_locally: false,
        excluded_by_label: false,
        active_lease: W::None,
        last_worker: W::None,
        last_epoch: 0,
        attempts: 0,
        cooldown_until: 0,
        pr_opened_at: W::None,
        merged_at: W::None,
        issue_close_warned: false,
        worktree_state: W::WtNoPrClean,
        unpushed_safe_4conds: true,
        last_worktree_action: W::WtNone,
        last_obs_seq: 0,
        last_webhook_observed_at: 0,
        escalated_reason: W::EscNone,
      }
      all {
        // BUG: omits `hasIssueConflict` check!
        W::tasks' = W::tasks.put(key, newTask),
        W::workers' = W::workers,
        W::repo_configs' = W::repo_configs,
        W::global_paused' = W::global_paused,
        W::dry_run' = W::dry_run,
        W::observe_mode' = W::observe_mode,
        W::host_res' = W::host_res,
        W::github' = W::github,
        W::next_epoch' = W::next_epoch,
        W::now' = W::now,
        W::metrics' = W::metrics,
        W::ghost' = W::ghost,
      }
    }
  }

  action step: bool = any {
    W::enqueueTask(1, 1, Set(1, 2), W::None, W::Normal, W::WtNoPrClean, true),
    buggyEnqueueOverlap(2, Set(2, 5)),
  }

  val targetInv: bool = W::issueDisjointnessInv
}
