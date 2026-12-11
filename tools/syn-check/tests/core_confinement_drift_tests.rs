//! `WS-LINT-010` の名前集合が `worksteal-domain` の公開遷移と一致し続けることを確かめるずれ検査。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use syn::{FnArg, ImplItem, Item, Type, UseTree, Visibility};
use syn_check::rules::core_confinement::{CONFINED_AGGREGATES, TRANSITION_FUNCTIONS, TRANSITION_METHODS};

fn domain_src() -> PathBuf {
  Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/worksteal-domain/src")
}

fn parse(path: &Path) -> syn::File {
  let source = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
  syn::parse_file(&source).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// `lib.rs` の `pub use <mod>::{…}` から、再公開名 → モジュール名の対応を得る。
fn reexports() -> BTreeMap<String, String> {
  let mut out = BTreeMap::new();
  for item in parse(&domain_src().join("lib.rs")).items {
    if let Item::Use(u) = item
      && matches!(u.vis, Visibility::Public(_))
      && let UseTree::Path(p) = &u.tree
    {
      collect_names(&p.tree, &p.ident.to_string(), &mut out);
    }
  }
  out
}

fn collect_names(tree: &UseTree, module: &str, out: &mut BTreeMap<String, String>) {
  match tree {
    | UseTree::Name(n) => {
      out.insert(n.ident.to_string(), module.to_string());
    },
    | UseTree::Group(g) => g.items.iter().for_each(|sub| collect_names(sub, module, out)),
    | _ => panic!("unexpected `pub use` form under `{module}` in worksteal-domain lib.rs"),
  }
}

fn is_mut_ref_to(ty: &Type, targets: &[&str]) -> bool {
  let Type::Reference(r) = ty else { return false };
  let Type::Path(p) = &*r.elem else { return false };
  r.mutability.is_some() && p.path.segments.last().is_some_and(|s| targets.contains(&s.ident.to_string().as_str()))
}

/// 再公開されたモジュールの `pub fn` のうち、第 1 引数が `&mut RepoPool` / `&mut SchedulerState` で、
/// しかも `lib.rs` から再公開されているもの（非公開モジュール `pool_queries` の補助関数を除くため積を取る）。
fn public_transition_functions(reexports: &BTreeMap<String, String>) -> BTreeSet<String> {
  let modules: BTreeSet<&String> = reexports.values().collect();
  let mut out = BTreeSet::new();
  for module in modules {
    let file = module_file(module);
    for item in parse(&file).items {
      if let Item::Fn(f) = item
        && matches!(f.vis, Visibility::Public(_))
        && let Some(FnArg::Typed(first)) = f.sig.inputs.first()
        && is_mut_ref_to(&first.ty, &["RepoPool", "SchedulerState"])
        && reexports.get(&f.sig.ident.to_string()) == Some(module)
      {
        out.insert(f.sig.ident.to_string());
      }
    }
  }
  out
}

/// `lib.rs` 直下のモジュールのファイル。`src/{module}.rs` を優先し、なければ `src/{module}/mod.rs` を使う。
fn module_file(module: &str) -> PathBuf {
  let flat = domain_src().join(format!("{module}.rs"));
  if flat.is_file() {
    return flat;
  }
  let nested = domain_src().join(module).join("mod.rs");
  assert!(nested.is_file(), "module `{module}` has neither src/{module}.rs nor src/{module}/mod.rs");
  nested
}

/// `src/` 配下の `.rs` を再帰的に集める（サブモジュールのディレクトリができても範囲を外さない）。
fn domain_files(dir: &Path, out: &mut Vec<PathBuf>) {
  for entry in fs::read_dir(dir).expect("read domain src") {
    let path = entry.expect("dir entry").path();
    if path.is_dir() {
      domain_files(&path, out);
    } else if path.extension().is_some_and(|e| e == "rs") {
      out.push(path);
    }
  }
}

/// `impl RepoPool` / `impl SchedulerState` の `pub fn` のうち、受け手が `&mut self` のもの。
fn mut_self_methods() -> BTreeSet<String> {
  let mut out = BTreeSet::new();
  let mut files = Vec::new();
  domain_files(&domain_src(), &mut files);
  for path in files {
    for item in parse(&path).items {
      let Item::Impl(block) = item else { continue };
      let Type::Path(self_ty) = &*block.self_ty else { continue };
      let is_target =
        self_ty.path.segments.last().is_some_and(|s| s.ident == "RepoPool" || s.ident == "SchedulerState");
      if !is_target || block.trait_.is_some() {
        continue;
      }
      for impl_item in block.items {
        if let ImplItem::Fn(f) = impl_item
          && matches!(f.vis, Visibility::Public(_))
          && let Some(FnArg::Receiver(recv)) = f.sig.inputs.first()
          && recv.reference.is_some()
          && recv.mutability.is_some()
        {
          out.insert(f.sig.ident.to_string());
        }
      }
    }
  }
  out
}

fn as_set(names: &[&str]) -> BTreeSet<String> {
  let set: BTreeSet<String> = names.iter().map(|s| (*s).to_string()).collect();
  assert_eq!(set.len(), names.len(), "duplicate entry in WS-LINT-010 name list");
  set
}

#[test]
fn transition_functions_match_domain_public_mut_pool_functions() {
  let domain = public_transition_functions(&reexports());
  let lint = as_set(TRANSITION_FUNCTIONS);
  let missing: Vec<&String> = domain.difference(&lint).collect();
  let stale: Vec<&String> = lint.difference(&domain).collect();
  assert!(missing.is_empty() && stale.is_empty(), "TRANSITION_FUNCTIONS drift: missing {missing:?}, stale {stale:?}");
}

#[test]
fn transition_methods_match_domain_mut_self_methods() {
  let domain = mut_self_methods();
  let lint = as_set(TRANSITION_METHODS);
  let missing: Vec<&String> = domain.difference(&lint).collect();
  let stale: Vec<&String> = lint.difference(&domain).collect();
  assert!(missing.is_empty() && stale.is_empty(), "TRANSITION_METHODS drift: missing {missing:?}, stale {stale:?}");
}

#[test]
fn confined_aggregates_are_public_domain_types() {
  let exported = reexports();
  for aggregate in CONFINED_AGGREGATES {
    assert!(exported.contains_key(*aggregate), "`{aggregate}` is not re-exported by worksteal-domain");
  }
}
