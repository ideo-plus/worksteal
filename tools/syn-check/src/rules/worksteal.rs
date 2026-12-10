//! `worksteal` Phase 0 domain and safety rules (`WS-LINT-001` through `WS-LINT-009`).

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
  Attribute, Expr, ExprCall, ExprMacro, ExprMethodCall, ExprUnsafe, Item, ItemFn, ItemImpl, ItemTrait, Lit, Type,
  TypePath, TypeTraitObject, UseTree,
};
use syn_check_judge::domain_policy::{DomainConstruct, PolicyScope, PolicyVerdict, judge_domain_construct};
use syn_check_judge::layer_boundary::CrateLayer;

use crate::model::{Violation, infer_layer, is_test_file_path};
use crate::rules::layout::has_cfg_test_attr;

const FORBIDDEN_STD_SUBMODS: &[&str] = &["io", "fs", "net", "process", "env", "time"];

const FORBIDDEN_SYNC_TYPES: &[&str] = &["Cell", "RefCell", "UnsafeCell", "Mutex", "RwLock", "Rc", "Arc"];

const FORBIDDEN_ITER_METHODS: &[&str] = &[
  "iter",
  "iter_mut",
  "into_iter",
  "map",
  "filter",
  "filter_map",
  "flat_map",
  "any",
  "all",
  "fold",
  "try_fold",
  "collect",
  "find",
  "position",
  "for_each",
  "zip",
  "enumerate",
];

const FORBIDDEN_SLICE_METHODS: &[&str] = &[
  "sort",
  "sort_unstable",
  "sort_by",
  "sort_by_key",
  "sort_unstable_by",
  "dedup",
  "dedup_by",
  "dedup_by_key",
  "binary_search",
  "binary_search_by",
  "binary_search_by_key",
  "contains",
];

/// Runs `WS-LINT-001` through `WS-LINT-009` (`WS-LINT-008` is also enforced by `type_per_file`).
pub fn check_worksteal_rules(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  let layer = infer_layer(file_path);
  let is_test_file = is_test_file_path(file_path);

  let mut visitor = WorkstealVisitor { file_path, layer, in_test_scope: is_test_file, out };
  visitor.check_attrs(&syntax.attrs);
  visitor.visit_file(syntax);
}

struct WorkstealVisitor<'a> {
  file_path: &'a str,
  layer: CrateLayer,
  in_test_scope: bool,
  out: &'a mut Vec<Violation>,
}

impl WorkstealVisitor<'_> {
  fn scope(&self) -> PolicyScope {
    if self.in_test_scope {
      PolicyScope::TestCode
    } else if self.layer == CrateLayer::Domain {
      PolicyScope::DomainProd
    } else {
      PolicyScope::ShellProd
    }
  }

  fn is_denied(&self, construct: DomainConstruct) -> bool {
    judge_domain_construct(self.scope(), construct) == PolicyVerdict::Denied
  }

  fn check_attrs(&mut self, attrs: &[Attribute]) {
    if !self.is_denied(DomainConstruct::AllowAttribute) {
      return;
    }
    for attr in attrs {
      if attr.path().is_ident("allow") {
        self.out.push(Violation {
          file: self.file_path.to_string(),
          line: attr.pound_token.span().start().line,
          rule: "WS-LINT-006".to_string(),
          message: "unauthorized `#[allow(...)]` attribute is forbidden in production code".to_string(),
        });
      }
    }
  }

  fn check_use_tree(&mut self, tree: &UseTree, prefix: &[String], line: usize) {
    match tree {
      | UseTree::Path(p) => {
        let mut next = prefix.to_vec();
        next.push(p.ident.to_string());
        self.check_path_segments(&next, line);
        self.check_use_tree(&p.tree, &next, line);
      },
      | UseTree::Name(n) => {
        let mut next = prefix.to_vec();
        next.push(n.ident.to_string());
        self.check_path_segments(&next, line);
      },
      | UseTree::Rename(r) => {
        let mut next = prefix.to_vec();
        next.push(r.ident.to_string());
        self.check_path_segments(&next, line);
      },
      | UseTree::Group(g) => {
        for sub in &g.items {
          self.check_use_tree(sub, prefix, line);
        }
      },
      | UseTree::Glob(_) => {},
    }
  }

  fn check_path_segments(&mut self, segs: &[String], line: usize) {
    // WS-LINT-001: std::io / fs / net / process / env / time
    if self.is_denied(DomainConstruct::StdIoOrEnv)
      && segs.len() >= 2
      && segs[0] == "std"
      && FORBIDDEN_STD_SUBMODS.contains(&segs[1].as_str())
    {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-001".to_string(),
        message: format!("`std::{}` is forbidden in `worksteal-domain`", segs[1]),
      });
    }

    // WS-LINT-002: sync / interior mutability / Rc / Arc
    if self.is_denied(DomainConstruct::SyncOrInteriorMut)
      && let Some(last) = segs.last()
      && is_forbidden_sync_ident(last)
    {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-002".to_string(),
        message: format!("synchronization / interior-mutability type `{last}` is forbidden in `worksteal-domain`"),
      });
    }

    // WS-LINT-009: String / str
    if self.is_denied(DomainConstruct::StringOrStr)
      && let Some(last) = segs.last()
      && (last == "String" || last == "str")
    {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-009".to_string(),
        message: format!("string type `{last}` is forbidden in `worksteal-domain` (Aeneas compatibility)"),
      });
    }
  }
}

impl<'ast> Visit<'ast> for WorkstealVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Item::Mod(item_mod) = item {
      let prev = self.in_test_scope;
      if has_cfg_test_attr(&item_mod.attrs) {
        self.in_test_scope = true;
      }
      self.check_attrs(&item_mod.attrs);
      visit::visit_item_mod(self, item_mod);
      self.in_test_scope = prev;
      return;
    }

    match item {
      | Item::Use(u) => {
        self.check_attrs(&u.attrs);
        self.check_use_tree(&u.tree, &[], u.use_token.span().start().line);
      },
      | Item::Fn(f) => {
        self.check_attrs(&f.attrs);
        self.check_unsafe_fn(f);
      },
      | Item::Impl(i) => {
        self.check_attrs(&i.attrs);
        self.check_unsafe_impl(i);
      },
      | Item::Trait(t) => {
        self.check_attrs(&t.attrs);
        self.check_unsafe_trait(t);
      },
      | Item::Struct(s) => self.check_attrs(&s.attrs),
      | Item::Enum(e) => self.check_attrs(&e.attrs),
      | Item::Type(t) => self.check_attrs(&t.attrs),
      | Item::Const(c) => self.check_attrs(&c.attrs),
      | Item::Static(s) => self.check_attrs(&s.attrs),
      | _ => {},
    }

    visit::visit_item(self, item);
  }

  fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
    self.check_attrs(&node.attrs);
    if node.sig.unsafety.is_some() && self.is_denied(DomainConstruct::UnsafeCode) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: node.sig.ident.span().start().line,
        rule: "WS-LINT-003".to_string(),
        message: format!("`unsafe fn {}` is forbidden in `worksteal-domain`", node.sig.ident),
      });
    }
    visit::visit_impl_item_fn(self, node);
  }

  fn visit_expr_unsafe(&mut self, node: &'ast ExprUnsafe) {
    if self.is_denied(DomainConstruct::UnsafeCode) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: node.unsafe_token.span().start().line,
        rule: "WS-LINT-003".to_string(),
        message: "`unsafe` block is forbidden in `worksteal-domain`".to_string(),
      });
    }
    visit::visit_expr_unsafe(self, node);
  }

  fn visit_type_path(&mut self, node: &'ast TypePath) {
    let segs: Vec<String> = node.path.segments.iter().map(|s| s.ident.to_string()).collect();
    let line = node.path.span().start().line;

    if self.is_denied(DomainConstruct::FloatType)
      && let Some(last) = segs.last()
      && (last == "f32" || last == "f64")
    {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-004".to_string(),
        message: format!("floating-point type `{last}` is forbidden in `worksteal-domain`; use integer `Permille`"),
      });
    }

    self.check_path_segments(&segs, line);
    visit::visit_type_path(self, node);
  }

  fn visit_type_trait_object(&mut self, node: &'ast TypeTraitObject) {
    if self.is_denied(DomainConstruct::DynTrait) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: node.span().start().line,
        rule: "WS-LINT-005".to_string(),
        message: "`dyn Trait` object is forbidden in `worksteal-domain`; use static dispatch".to_string(),
      });
    }
    visit::visit_type_trait_object(self, node);
  }

  fn visit_type(&mut self, ty: &'ast Type) {
    if let Type::Reference(r) = ty
      && let Type::Path(tp) = &*r.elem
      && tp.path.is_ident("str")
      && self.is_denied(DomainConstruct::StringOrStr)
    {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: r.and_token.span().start().line,
        rule: "WS-LINT-009".to_string(),
        message: "`&str` is forbidden in `worksteal-domain` (Aeneas compatibility)".to_string(),
      });
      return;
    }
    visit::visit_type(self, ty);
  }

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    let name = node.method.to_string();
    let line = node.method.span().start().line;

    if (name == "unwrap" || name == "expect") && self.is_denied(DomainConstruct::PanicOrIncomplete) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-006".to_string(),
        message: format!("`.{name}()` is forbidden in production code"),
      });
    }

    if FORBIDDEN_ITER_METHODS.contains(&name.as_str()) && self.is_denied(DomainConstruct::IteratorCombinator) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-009".to_string(),
        message: format!(
          "iterator combinator `.{name}()` is forbidden in `worksteal-domain`; use explicit index `while` loops"
        ),
      });
    }

    if FORBIDDEN_SLICE_METHODS.contains(&name.as_str()) && self.is_denied(DomainConstruct::HighLevelSliceOp) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line,
        rule: "WS-LINT-009".to_string(),
        message: format!(
          "high-level slice/Vec method `.{name}()` is forbidden in `worksteal-domain`; use explicit index `while` loops"
        ),
      });
    }

    // WS-LINT-007: destructive git force-push args in worksteal-runtime
    if !self.in_test_scope && self.layer == CrateLayer::Runtime && (name == "arg" || name == "args") {
      for arg in &node.args {
        check_force_push_expr(self.file_path, arg, self.out);
      }
    }

    visit::visit_expr_method_call(self, node);
  }

  fn visit_expr_macro(&mut self, node: &'ast ExprMacro) {
    if let Some(last) = node.mac.path.segments.last() {
      let name = last.ident.to_string();
      if (name == "todo" || name == "unimplemented") && self.is_denied(DomainConstruct::PanicOrIncomplete) {
        self.out.push(Violation {
          file: self.file_path.to_string(),
          line: last.ident.span().start().line,
          rule: "WS-LINT-006".to_string(),
          message: format!("`{name}!()` macro is forbidden in production code"),
        });
      }
    }
    visit::visit_expr_macro(self, node);
  }

  fn visit_expr_call(&mut self, node: &'ast ExprCall) {
    if !self.in_test_scope
      && self.layer == CrateLayer::Domain
      && let Expr::Path(ep) = &*node.func
    {
      let segs: Vec<String> = ep.path.segments.iter().map(|s| s.ident.to_string()).collect();
      self.check_path_segments(&segs, ep.path.span().start().line);
    }
    visit::visit_expr_call(self, node);
  }

  fn visit_expr(&mut self, expr: &'ast Expr) {
    if !self.in_test_scope
      && self.layer == CrateLayer::Runtime
      && let Expr::Lit(expr_lit) = expr
      && let Lit::Str(lit_str) = &expr_lit.lit
    {
      let val = lit_str.value();
      if val.contains("git push --force") || val.contains("git push -f") || val.contains("push --force") {
        self.out.push(Violation {
          file: self.file_path.to_string(),
          line: lit_str.span().start().line,
          rule: "WS-LINT-007".to_string(),
          message: "embedding destructive `git push --force` / `-f` command is forbidden in `worksteal-runtime`"
            .to_string(),
        });
      }
    }
    visit::visit_expr(self, expr);
  }
}

impl WorkstealVisitor<'_> {
  fn check_unsafe_fn(&mut self, f: &ItemFn) {
    if f.sig.unsafety.is_some() && self.is_denied(DomainConstruct::UnsafeCode) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: f.sig.ident.span().start().line,
        rule: "WS-LINT-003".to_string(),
        message: format!("`unsafe fn {}` is forbidden in `worksteal-domain`", f.sig.ident),
      });
    }
  }

  fn check_unsafe_impl(&mut self, i: &ItemImpl) {
    if i.unsafety.is_some() && self.is_denied(DomainConstruct::UnsafeCode) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: i.impl_token.span().start().line,
        rule: "WS-LINT-003".to_string(),
        message: "`unsafe impl` is forbidden in `worksteal-domain`".to_string(),
      });
    }
  }

  fn check_unsafe_trait(&mut self, t: &ItemTrait) {
    if t.unsafety.is_some() && self.is_denied(DomainConstruct::UnsafeCode) {
      self.out.push(Violation {
        file: self.file_path.to_string(),
        line: t.ident.span().start().line,
        rule: "WS-LINT-003".to_string(),
        message: format!("`unsafe trait {}` is forbidden in `worksteal-domain`", t.ident),
      });
    }
  }
}

fn is_forbidden_sync_ident(ident: &str) -> bool {
  FORBIDDEN_SYNC_TYPES.contains(&ident) || ident.starts_with("Atomic")
}

fn check_force_push_expr(file_path: &str, expr: &Expr, out: &mut Vec<Violation>) {
  match expr {
    | Expr::Lit(expr_lit) => {
      if let Lit::Str(s) = &expr_lit.lit {
        let v = s.value();
        if v == "--force" || v == "-f" || v == "--force-with-lease" {
          out.push(Violation {
            file: file_path.to_string(),
            line: s.span().start().line,
            rule: "WS-LINT-007".to_string(),
            message: format!("destructive git argument `{v}` is forbidden in `worksteal-runtime`"),
          });
        }
      }
    },
    | Expr::Array(arr) => {
      for elem in &arr.elems {
        check_force_push_expr(file_path, elem, out);
      }
    },
    | Expr::Reference(r) => check_force_push_expr(file_path, &r.expr, out),
    | _ => {},
  }
}
