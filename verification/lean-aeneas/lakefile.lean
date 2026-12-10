import Lake
open Lake DSL

require aeneas from ".aeneas/backends/lean"

package «worksteal_lean_aeneas» where
  extraDepTargets := #[`heavyQueueGuard]

/-- Guard ensuring local `lake build` runs inside `heavy-queue run --kind lean` (or `--exclusive`) or GitHub Actions. -/
target heavyQueueGuard : Unit := do
  if (← IO.getEnv "GITHUB_ACTIONS") == some "true" then return .pure ()
  if let some ticket := ← IO.getEnv "HEAVY_QUEUE_HELD" then
    if (← System.FilePath.pathExists ticket) && (← System.FilePath.pathExists (ticket ++ ".started")) then
      let text ← IO.FS.readFile ticket
      if ["\"kind\": \"lean\"", "\"exclusive\": true"].any (fun mark => (text.splitOn mark).length > 1) then
        return .pure ()
  error "lake build must run inside `heavy-queue run --kind lean -- ...` (or `--exclusive`) on local hosts."

@[default_target]
lean_lib «WorkstealDomain» where
  leanOptions := #[⟨`warningAsError, true⟩]

@[default_target]
lean_lib «WorkstealDomainProofs» where
  globs := #[.andSubmodules `WorkstealDomainProofs]
  leanOptions := #[⟨`warningAsError, true⟩]

@[default_target]
lean_lib «SynCheckJudge» where
  leanOptions := #[⟨`warningAsError, true⟩]

@[default_target]
lean_lib «SynCheckJudgeProofs» where
  globs := #[.andSubmodules `SynCheckJudgeProofs]
  leanOptions := #[⟨`warningAsError, true⟩]

@[default_target]
lean_lib «AxiomAudit» where
  leanOptions := #[⟨`warningAsError, true⟩]
