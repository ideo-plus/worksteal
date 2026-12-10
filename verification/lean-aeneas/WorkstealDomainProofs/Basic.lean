import WorkstealDomain

/-! 証明全体で共有する基本インスタンス。 -/

open worksteal_domain

namespace WorkstealDomainProofs

deriving instance DecidableEq for task_key.TaskKey

end WorkstealDomainProofs
