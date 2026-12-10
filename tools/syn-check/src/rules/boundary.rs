//! `port_adaptor_boundary`, `cfg_std_forbid`, and `lock_callback` rules.

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, ExprCall, ExprMethodCall, Item, Local, Pat, Stmt, UseTree};
use syn_check_judge::layer_boundary::{BoundaryVerdict, CrateLayer, TargetDependency, judge_layer_boundary};
use syn_check_judge::lock_callback::{LockEvent, LockViolationKind, judge_lock_sequence};

use crate::model::{Violation, infer_layer, is_test_file_path};
use crate::rules::layout::has_cfg_test_attr;

const FORBIDDEN_DOMAIN_CRATES: &[&str] =
  &["tokio", "async_std", "smol", "rusqlite", "sqlx", "reqwest", "hyper", "axum", "serde_yaml", "clap"];

/// Runs `port_adaptor_boundary`, `cfg_std_forbid`, and `lock_callback`.
pub fn check_boundary_rules(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  let layer = infer_layer(file_path);
  let is_test_file = is_test_file_path(file_path);

  if !is_test_file && layer == CrateLayer::Domain {
    check_cfg_std_attrs(file_path, &syntax.attrs, out);
  }

  let mut visitor = BoundaryVisitor { file_path, layer, in_test_scope: is_test_file, out };
  visitor.visit_file(syntax);
}

struct BoundaryVisitor<'a> {
  file_path: &'a str,
  layer: CrateLayer,
  in_test_scope: bool,
  out: &'a mut Vec<Violation>,
}

impl<'ast> Visit<'ast> for BoundaryVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Item::Mod(item_mod) = item {
      let prev = self.in_test_scope;
      if has_cfg_test_attr(&item_mod.attrs) {
        self.in_test_scope = true;
      }
      if !self.in_test_scope && self.layer == CrateLayer::Domain {
        check_cfg_std_attrs(self.file_path, &item_mod.attrs, self.out);
      }
      visit::visit_item_mod(self, item_mod);
      self.in_test_scope = prev;
      return;
    }

    if !self.in_test_scope {
      match item {
        | Item::Use(item_use) => {
          if self.layer == CrateLayer::Domain {
            check_cfg_std_attrs(self.file_path, &item_use.attrs, self.out);
          }
          check_use_tree_boundary(
            self.file_path,
            self.layer,
            &item_use.tree,
            item_use.use_token.span().start().line,
            self.out,
          );
        },
        | Item::ExternCrate(ec) => {
          if self.layer == CrateLayer::Domain && ec.ident == "std" {
            self.out.push(Violation {
              file: self.file_path.to_string(),
              line: ec.ident.span().start().line,
              rule: "cfg_std_forbid".to_string(),
              message: "`extern crate std` is forbidden in `worksteal-domain`".to_string(),
            });
          }
        },
        | Item::Fn(f) => {
          if self.layer == CrateLayer::Domain {
            check_cfg_std_attrs(self.file_path, &f.attrs, self.out);
          }
        },
        | Item::Struct(s) => {
          if self.layer == CrateLayer::Domain {
            check_cfg_std_attrs(self.file_path, &s.attrs, self.out);
          }
        },
        | Item::Enum(e) => {
          if self.layer == CrateLayer::Domain {
            check_cfg_std_attrs(self.file_path, &e.attrs, self.out);
          }
        },
        | Item::Impl(i) => {
          if self.layer == CrateLayer::Domain {
            check_cfg_std_attrs(self.file_path, &i.attrs, self.out);
          }
        },
        | _ => {},
      }
    }

    visit::visit_item(self, item);
  }

  fn visit_path(&mut self, path: &'ast syn::Path) {
    if !self.in_test_scope
      && let Some(first) = path.segments.first()
    {
      let root = first.ident.to_string();
      let line = first.ident.span().start().line;
      if self.layer == CrateLayer::Domain && root == "std" {
        self.out.push(Violation {
          file: self.file_path.to_string(),
          line,
          rule: "cfg_std_forbid".to_string(),
          message: "`std::...` path reference is forbidden in `worksteal-domain`".to_string(),
        });
      }
      if let Some(target) = classify_root_crate(&root)
        && target != TargetDependency::Std
        && judge_layer_boundary(self.layer, target) == BoundaryVerdict::Forbidden
      {
        self.out.push(Violation {
          file: self.file_path.to_string(),
          line,
          rule: "port_adaptor_boundary".to_string(),
          message: format!("layer {:?} is forbidden from referencing `{root}`", self.layer),
        });
      }
    }
    visit::visit_path(self, path);
  }

  fn visit_block(&mut self, block: &'ast Block) {
    if !self.in_test_scope {
      check_block_lock_callback(self.file_path, block, self.out);
    }
    visit::visit_block(self, block);
  }
}

fn check_cfg_std_attrs(file_path: &str, attrs: &[Attribute], out: &mut Vec<Violation>) {
  for attr in attrs {
    if attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr") {
      let text = quote::quote!(#attr).to_string();
      if text.contains("feature") && text.contains("\"std\"") {
        out.push(Violation {
          file: file_path.to_string(),
          line: attr.pound_token.span().start().line,
          rule: "cfg_std_forbid".to_string(),
          message: "`#[cfg(feature = \"std\")]` is forbidden in `worksteal-domain`".to_string(),
        });
      }
    }
  }
}

fn check_use_tree_boundary(file_path: &str, layer: CrateLayer, tree: &UseTree, line: usize, out: &mut Vec<Violation>) {
  match tree {
    | UseTree::Path(p) => {
      let root = p.ident.to_string();
      if layer == CrateLayer::Domain && root == "std" {
        out.push(Violation {
          file: file_path.to_string(),
          line,
          rule: "cfg_std_forbid".to_string(),
          message: "`use std::...` is forbidden in `worksteal-domain`".to_string(),
        });
        return;
      }
      if let Some(target) = classify_root_crate(&root)
        && judge_layer_boundary(layer, target) == BoundaryVerdict::Forbidden
      {
        out.push(Violation {
          file: file_path.to_string(),
          line,
          rule: "port_adaptor_boundary".to_string(),
          message: format!("layer {:?} is forbidden from importing `{root}`", layer),
        });
      }
    },
    | UseTree::Group(g) => {
      for sub in &g.items {
        check_use_tree_boundary(file_path, layer, sub, line, out);
      }
    },
    | UseTree::Name(n) => {
      let root = n.ident.to_string();
      if let Some(target) = classify_root_crate(&root)
        && judge_layer_boundary(layer, target) == BoundaryVerdict::Forbidden
      {
        out.push(Violation {
          file: file_path.to_string(),
          line,
          rule: "port_adaptor_boundary".to_string(),
          message: format!("layer {:?} is forbidden from importing `{root}`", layer),
        });
      }
    },
    | UseTree::Rename(_) | UseTree::Glob(_) => {},
  }
}

fn classify_root_crate(root: &str) -> Option<TargetDependency> {
  match root {
    | "worksteal_domain" => Some(TargetDependency::Domain),
    | "worksteal_runtime" => Some(TargetDependency::Runtime),
    | "worksteal_cli" => Some(TargetDependency::Cli),
    | "std" => Some(TargetDependency::Std),
    | other if FORBIDDEN_DOMAIN_CRATES.contains(&other) => Some(TargetDependency::ForbiddenExternal),
    | _ => None,
  }
}

fn check_block_lock_callback(file_path: &str, block: &Block, out: &mut Vec<Violation>) {
  let mut guard_names: Vec<String> = Vec::new();
  let mut events: Vec<LockEvent> = Vec::new();
  let mut lines: Vec<usize> = Vec::new();

  for stmt in &block.stmts {
    match stmt {
      | Stmt::Local(local) => lower_local(local, &mut guard_names, &mut events, &mut lines),
      | Stmt::Expr(expr, _) => lower_expr_stmt(expr, &guard_names, &mut events, &mut lines),
      | Stmt::Item(_) | Stmt::Macro(_) => {},
    }
  }

  if let Some(finding) = judge_lock_sequence(&events) {
    let line = lines.get(finding.event_index).copied().unwrap_or(1);
    let detail = match finding.kind {
      | LockViolationKind::CallbackUnderLock => {
        "invoking a callback or closure while holding a lock guard is forbidden; release the lock first"
      },
      | LockViolationKind::DropUnderLock => {
        "dropping a non-guard value while holding a lock guard is forbidden; move drop outside the lock scope"
      },
    };
    out.push(Violation {
      file: file_path.to_string(),
      line,
      rule: "lock_callback".to_string(),
      message: detail.to_string(),
    });
  }
}

fn lower_local(local: &Local, guard_names: &mut Vec<String>, events: &mut Vec<LockEvent>, lines: &mut Vec<usize>) {
  let Some(init) = &local.init else {
    return;
  };
  if expr_acquires_lock(&init.expr) {
    if let Some(name) = pat_ident(&local.pat) {
      guard_names.push(name);
    }
    events.push(LockEvent::AcquireLock);
    lines.push(local.let_token.span().start().line);
  }
}

fn lower_expr_stmt(expr: &Expr, guard_names: &[String], events: &mut Vec<LockEvent>, lines: &mut Vec<usize>) {
  match expr {
    | Expr::Call(call) => {
      if is_drop_call(call) {
        if let Some(first_arg) = call.args.first()
          && let Some(arg_name) = expr_ident(first_arg)
          && guard_names.iter().any(|g| g == &arg_name)
        {
          events.push(LockEvent::ReleaseLock);
          lines.push(call.func.span().start().line);
        } else {
          events.push(LockEvent::DropArbitraryValue);
          lines.push(call.func.span().start().line);
        }
      } else if is_callback_call(call) {
        events.push(LockEvent::InvokeCallback);
        lines.push(call.func.span().start().line);
      }
    },
    | Expr::MethodCall(method) => {
      if is_lock_method(method) {
        events.push(LockEvent::AcquireLock);
        lines.push(method.method.span().start().line);
      } else if is_callback_method(method) {
        events.push(LockEvent::InvokeCallback);
        lines.push(method.method.span().start().line);
      }
    },
    | _ => {},
  }
}

fn expr_acquires_lock(expr: &Expr) -> bool {
  match expr {
    | Expr::MethodCall(m) => is_lock_method(m) || expr_acquires_lock(&m.receiver),
    | Expr::Try(t) => expr_acquires_lock(&t.expr),
    | Expr::Await(a) => expr_acquires_lock(&a.base),
    | _ => false,
  }
}

fn is_lock_method(method: &ExprMethodCall) -> bool {
  matches!(method.method.to_string().as_str(), "lock" | "try_lock" | "read" | "try_read" | "write" | "try_write")
}

fn is_drop_call(call: &ExprCall) -> bool {
  if let Expr::Path(p) = &*call.func
    && let Some(last) = p.path.segments.last()
  {
    return last.ident == "drop";
  }
  false
}

fn is_callback_call(call: &ExprCall) -> bool {
  if let Expr::Path(p) = &*call.func
    && let Some(last) = p.path.segments.last()
  {
    let name = last.ident.to_string();
    return name.contains("callback") || name.contains("listener") || name.contains("hook") || name == "cb";
  }
  false
}

fn is_callback_method(method: &ExprMethodCall) -> bool {
  let name = method.method.to_string();
  name.contains("callback") || name.contains("on_event") || name == "notify" || name == "invoke"
}

fn pat_ident(pat: &Pat) -> Option<String> {
  match pat {
    | Pat::Ident(p) => Some(p.ident.to_string()),
    | Pat::Type(t) => pat_ident(&t.pat),
    | _ => None,
  }
}

fn expr_ident(expr: &Expr) -> Option<String> {
  if let Expr::Path(p) = expr {
    return p.path.get_ident().map(ToString::to_string);
  }
  None
}
