import Lake
open Lake DSL

require aeneas from ".aeneas/backends/lean"

package «worksteal_lean_aeneas»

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
