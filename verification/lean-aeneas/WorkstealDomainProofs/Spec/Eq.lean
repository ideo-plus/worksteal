import WorkstealDomainProofs.Spec.PSpec

/-! 列挙型・キーの比較の評価。抽出コードは比較を `read_discriminant` と `ne.trait_default` で書くため、
`decide` の値へ写しておく。 -/

open Aeneas Aeneas.Std Result
open worksteal_domain

namespace WorkstealDomainProofs

deriving instance DecidableEq for task_state.TaskState
deriving instance DecidableEq for worker_slot_state.WorkerSlotState

theorem taskState_eq_eq (a b : task_state.TaskState) :
    task_state.TaskState.Insts.CoreCmpPartialEqTaskState.eq a b = ok (decide (a = b)) := by
  cases a <;> cases b <;> simp [task_state.TaskState.Insts.CoreCmpPartialEqTaskState.eq, task_state.TaskState.read_discriminant]

theorem taskState_ne_eq (a b : task_state.TaskState) :
    core.cmp.PartialEq.ne.trait_default task_state.TaskState.Insts.CoreCmpPartialEqTaskState a b =
      ok (decide (a ≠ b)) := by
  simp [core.cmp.PartialEq.ne.trait_default, core.cmp.PartialEq.ne.default, taskState_eq_eq]

theorem slotState_eq_eq (a b : worker_slot_state.WorkerSlotState) :
    worker_slot_state.WorkerSlotState.Insts.CoreCmpPartialEqWorkerSlotState.eq a b = ok (decide (a = b)) := by
  cases a <;> cases b <;> simp [worker_slot_state.WorkerSlotState.Insts.CoreCmpPartialEqWorkerSlotState.eq, worker_slot_state.WorkerSlotState.read_discriminant]

theorem slotState_ne_eq (a b : worker_slot_state.WorkerSlotState) :
    core.cmp.PartialEq.ne.trait_default worker_slot_state.WorkerSlotState.Insts.CoreCmpPartialEqWorkerSlotState a b =
      ok (decide (a ≠ b)) := by
  simp [core.cmp.PartialEq.ne.trait_default, core.cmp.PartialEq.ne.default, slotState_eq_eq]

theorem workerKey_eq_eq (a b : worker_key.WorkerKey) :
    worker_key.WorkerKey.Insts.CoreCmpPartialEqWorkerKey.eq a b = ok (decide (a = b)) := rfl

theorem issueNumber_ne_eq (a b : issue_number.IssueNumber) :
    core.cmp.PartialEq.ne.trait_default issue_number.IssueNumber.Insts.CoreCmpPartialEqIssueNumber a b =
      ok (decide (a ≠ b)) := by
  by_cases h : a = b <;>
    simp [core.cmp.PartialEq.ne.trait_default, core.cmp.PartialEq.ne.default,
      issue_number.IssueNumber.Insts.CoreCmpPartialEqIssueNumber.eq, h]

end WorkstealDomainProofs
