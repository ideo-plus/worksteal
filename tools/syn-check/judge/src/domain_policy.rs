//! Pure judgment table for `worksteal` Functional Core and production-code policies.

/// Scope in which a syntax construct appeared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyScope {
  /// Non-test code inside `worksteal-domain`.
  DomainProd,
  /// Non-test code inside `worksteal-runtime` or `worksteal-cli`.
  ShellProd,
  /// Code inside `#[cfg(test)]` or `tests/`.
  TestCode,
}

/// Syntax construct classified by the AST frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DomainConstruct {
  /// `std::io`, `std::fs`, `std::net`, `std::process`, `std::env`, `std::time`.
  StdIoOrEnv,
  /// `Cell`, `RefCell`, `UnsafeCell`, `Mutex`, `RwLock`, `Atomic*`, `Rc`, `Arc`.
  SyncOrInteriorMut,
  /// `unsafe` block, `unsafe fn`, `unsafe impl`, or `unsafe trait`.
  UnsafeCode,
  /// `f32` or `f64` floating-point type.
  FloatType,
  /// `dyn Trait` dynamic dispatch.
  DynTrait,
  /// `String`, `str`, or string methods.
  StringOrStr,
  /// `Iterator` combinators (`.iter()`, `.map()`, `.filter()`, `.any()`, etc.).
  IteratorCombinator,
  /// High-level slice/Vec helpers (`sort`, `sort_unstable`, `dedup`, `binary_search`, `contains`).
  HighLevelSliceOp,
  /// `#[allow(...)]` attribute.
  AllowAttribute,
  /// `unwrap()`, `expect()`, `todo!()`, `unimplemented!()`.
  PanicOrIncomplete,
}

/// Verdict for a classified construct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyVerdict {
  /// Permitted in this scope.
  Allowed,
  /// Prohibited in this scope.
  Denied,
}

/// Judges whether `construct` is permitted in `scope`.
pub const fn judge_domain_construct(scope: PolicyScope, construct: DomainConstruct) -> PolicyVerdict {
  match scope {
    | PolicyScope::TestCode => PolicyVerdict::Allowed,
    | PolicyScope::DomainProd => PolicyVerdict::Denied,
    | PolicyScope::ShellProd => match construct {
      | DomainConstruct::AllowAttribute | DomainConstruct::PanicOrIncomplete => PolicyVerdict::Denied,
      | DomainConstruct::StdIoOrEnv
      | DomainConstruct::SyncOrInteriorMut
      | DomainConstruct::UnsafeCode
      | DomainConstruct::FloatType
      | DomainConstruct::DynTrait
      | DomainConstruct::StringOrStr
      | DomainConstruct::IteratorCombinator
      | DomainConstruct::HighLevelSliceOp => PolicyVerdict::Allowed,
    },
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn domain_prod_denies_all_restricted_constructs() {
    assert_eq!(judge_domain_construct(PolicyScope::DomainProd, DomainConstruct::FloatType), PolicyVerdict::Denied);
    assert_eq!(judge_domain_construct(PolicyScope::DomainProd, DomainConstruct::StringOrStr), PolicyVerdict::Denied);
    assert_eq!(
      judge_domain_construct(PolicyScope::DomainProd, DomainConstruct::HighLevelSliceOp),
      PolicyVerdict::Denied
    );
  }

  #[test]
  fn shell_prod_denies_allow_and_panic_but_allows_shell_constructs() {
    assert_eq!(judge_domain_construct(PolicyScope::ShellProd, DomainConstruct::AllowAttribute), PolicyVerdict::Denied);
    assert_eq!(
      judge_domain_construct(PolicyScope::ShellProd, DomainConstruct::PanicOrIncomplete),
      PolicyVerdict::Denied
    );
    assert_eq!(judge_domain_construct(PolicyScope::ShellProd, DomainConstruct::StringOrStr), PolicyVerdict::Allowed);
  }

  #[test]
  fn test_code_permits_test_helpers() {
    assert_eq!(
      judge_domain_construct(PolicyScope::TestCode, DomainConstruct::PanicOrIncomplete),
      PolicyVerdict::Allowed
    );
  }
}
