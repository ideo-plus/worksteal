//! Pure layer-boundary dependency judgment.

/// Architectural layer of a source file being analyzed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrateLayer {
  /// Functional Core (`worksteal-domain`).
  Domain,
  /// Imperative Shell runtime (`worksteal-runtime`).
  Runtime,
  /// CLI entrypoint (`worksteal-cli`).
  Cli,
  /// Unclassified crate or standalone snippet.
  Other,
}

/// Dependency target observed in a `use` item or path expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetDependency {
  /// Reference to `worksteal_domain`.
  Domain,
  /// Reference to `worksteal_runtime`.
  Runtime,
  /// Reference to `worksteal_cli`.
  Cli,
  /// Reference to Rust `std`.
  Std,
  /// Reference to a disallowed external I/O or runtime crate in Core.
  ForbiddenExternal,
}

/// Result of evaluating a layer dependency edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundaryVerdict {
  /// Dependency direction is permitted.
  Allowed,
  /// Dependency violates unidirectional Shell -> Core layering.
  Forbidden,
}

/// Judges whether `layer` is allowed to reference `dep`.
pub const fn judge_layer_boundary(layer: CrateLayer, dep: TargetDependency) -> BoundaryVerdict {
  match (layer, dep) {
    | (CrateLayer::Domain, TargetDependency::Domain) => BoundaryVerdict::Allowed,
    | (CrateLayer::Domain, TargetDependency::Runtime)
    | (CrateLayer::Domain, TargetDependency::Cli)
    | (CrateLayer::Domain, TargetDependency::Std)
    | (CrateLayer::Domain, TargetDependency::ForbiddenExternal) => BoundaryVerdict::Forbidden,
    | (CrateLayer::Runtime, TargetDependency::Cli) => BoundaryVerdict::Forbidden,
    | (CrateLayer::Runtime, TargetDependency::Domain)
    | (CrateLayer::Runtime, TargetDependency::Runtime)
    | (CrateLayer::Runtime, TargetDependency::Std)
    | (CrateLayer::Runtime, TargetDependency::ForbiddenExternal) => BoundaryVerdict::Allowed,
    | (CrateLayer::Cli, _) | (CrateLayer::Other, _) => BoundaryVerdict::Allowed,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn domain_rejects_shell_std_and_external() {
    assert_eq!(judge_layer_boundary(CrateLayer::Domain, TargetDependency::Domain), BoundaryVerdict::Allowed);
    assert_eq!(judge_layer_boundary(CrateLayer::Domain, TargetDependency::Runtime), BoundaryVerdict::Forbidden);
    assert_eq!(judge_layer_boundary(CrateLayer::Domain, TargetDependency::Cli), BoundaryVerdict::Forbidden);
    assert_eq!(judge_layer_boundary(CrateLayer::Domain, TargetDependency::Std), BoundaryVerdict::Forbidden);
    assert_eq!(
      judge_layer_boundary(CrateLayer::Domain, TargetDependency::ForbiddenExternal),
      BoundaryVerdict::Forbidden
    );
  }

  #[test]
  fn runtime_rejects_cli_but_allows_domain_and_std() {
    assert_eq!(judge_layer_boundary(CrateLayer::Runtime, TargetDependency::Domain), BoundaryVerdict::Allowed);
    assert_eq!(judge_layer_boundary(CrateLayer::Runtime, TargetDependency::Std), BoundaryVerdict::Allowed);
    assert_eq!(judge_layer_boundary(CrateLayer::Runtime, TargetDependency::Cli), BoundaryVerdict::Forbidden);
  }
}
