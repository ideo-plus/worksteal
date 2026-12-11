//! `WS-LINT-010` (`core_state_confinement`): only `worksteal-runtime`'s `core_gateway` may mutate or build domain
//! aggregates.
//!
//! Outside the allowed path, Shell production code must not import or call the public domain transitions, must not
//! call the transition methods with distinctive names, must not hold `&mut` to a domain aggregate, and must not build
//! one. Inside the allowed path, the transitions and aggregates must not leak back out through re-exports or type
//! aliases. The name sets are public so that the drift test can compare them with `worksteal-domain`.

use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
  Expr, ExprMethodCall, ExprPath, ExprStruct, Fields, GenericArgument, ImplItem, Item, ItemImpl, ItemMod, ItemType,
  ItemUse, Lit, Macro, Meta, PathArguments, ReturnType, Signature, Token, Type, TypeReference, UseTree, Visibility,
};
use syn_check_judge::layer_boundary::CrateLayer;

use crate::model::{Violation, infer_layer, is_test_file_path};
use crate::rules::layout::has_cfg_test_attr;

/// Public free functions of `worksteal-domain` whose first parameter is `&mut RepoPool` or `&mut SchedulerState`.
pub const TRANSITION_FUNCTIONS: &[&str] = &[
  "enqueue_task",
  "link_pr_to_task",
  "exclude_task",
  "unexclude_task",
  "reprioritize_task",
  "set_pool_paused",
  "pause_repo",
  "resume_repo",
  "complete_awaiting_task_manually",
  "recover_escalated_task",
  "verify_merged_issue_closures",
  "tick_cooldown",
  "promote_stale_prs",
  "verify_fencing_and_complete",
  "verify_fencing_and_update_status",
  "on_merge_queue_entered",
  "on_merge_queue_merged",
  "on_merge_queue_ejected",
  "schedule_next",
  "steal_task",
  "apply_max_workers_reload",
  "apply_github_observation",
  "schedule_and_steal",
  "evaluate_heartbeat",
  "escalate_task",
  "complete_escalated_task",
];

/// `&mut self` methods of `RepoPool` and `SchedulerState`. All of them have names distinctive enough to forbid by
/// name; generic names such as `push_unique` would also hit Shell-owned types and are guarded by
/// [`CONFINED_AGGREGATES`] instead.
pub const TRANSITION_METHODS: &[&str] = &[
  "register_worker",
  "recover_faulted_worker",
  "enqueue_local_task",
  "add_pool",
  "set_global_paused",
  "set_host_budget",
  "remove_pool",
];

/// Domain aggregates that Shell code outside `core_gateway` may neither borrow mutably nor construct.
pub const CONFINED_AGGREGATES: &[&str] =
  &["SchedulerState", "RepoPool", "Task", "WorkerSlot", "GlobalPriorityQueue", "LocalDeque", "Lease", "RetryTracker"];

const RULE_ID: &str = "WS-LINT-010";
const DOMAIN_CRATE: &str = "worksteal_domain";
const ALLOWED_FILE: &str = "crates/worksteal-runtime/src/core_gateway.rs";
const ALLOWED_DIR: &str = "crates/worksteal-runtime/src/core_gateway/";

/// Runs `WS-LINT-010` on Shell (`worksteal-runtime` / `worksteal-cli`) production code.
pub fn check_core_confinement(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  if !matches!(infer_layer(file_path), CrateLayer::Runtime | CrateLayer::Cli) || is_test_file_path(file_path) {
    return;
  }
  let gateway = gateway_location(file_path);
  let mut visitor = ConfinementVisitor { file_path, gateway, in_test_scope: false, out };
  visitor.visit_file(syntax);
}

/// Where a file sits relative to the allowed path. The match is a separator-aware prefix of the normalized relative
/// path, so a look-alike directory elsewhere (`…/x/worksteal-runtime/src/core_gateway/a.rs`) is not allowed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GatewayLocation {
  Outside,
  /// `core_gateway.rs` itself: `pub(super)` there reaches the crate root.
  Root,
  /// A file under `core_gateway/`: `pub(super)` stays inside the gateway.
  Child,
}

fn gateway_location(file_path: &str) -> GatewayLocation {
  let normalized = file_path.replace('\\', "/");
  let relative = normalized.trim_start_matches("./");
  if relative == ALLOWED_FILE {
    GatewayLocation::Root
  } else if relative.starts_with(ALLOWED_DIR) {
    GatewayLocation::Child
  } else {
    GatewayLocation::Outside
  }
}

struct ConfinementVisitor<'a> {
  file_path: &'a str,
  gateway: GatewayLocation,
  in_test_scope: bool,
  out: &'a mut Vec<Violation>,
}

impl ConfinementVisitor<'_> {
  fn in_gateway(&self) -> bool {
    self.gateway != GatewayLocation::Outside
  }

  fn active(&self) -> bool {
    !self.in_test_scope && !self.in_gateway()
  }

  /// Whether `vis` lets the item escape `core_gateway` (inside the gateway only).
  fn leaks(&self, vis: &Visibility) -> bool {
    match vis {
      | Visibility::Inherited => false,
      | Visibility::Public(_) => true,
      | Visibility::Restricted(r) => {
        let first = r.path.segments.first().map(|s| s.ident.to_string()).unwrap_or_default();
        match first.as_str() {
          | "self" => false,
          | "super" => self.gateway == GatewayLocation::Root,
          | _ => true,
        }
      },
    }
  }

  fn report(&mut self, line: usize, message: String) {
    self.out.push(Violation { file: self.file_path.to_string(), line, rule: RULE_ID.to_string(), message });
  }

  fn report_transition(&mut self, line: usize, name: &str) {
    self.report(
      line,
      format!(
        "`{name}` は `core_gateway` の外から呼べません。`GatewayCommand` に変種を追加して `CoreGateway::prepare` から呼んでください"
      ),
    );
  }

  fn check_use(&mut self, item: &ItemUse) {
    let line = item.use_token.span().start().line;
    if self.in_gateway() {
      if self.leaks(&item.vis) {
        for name in transition_names_in_use(&item.tree) {
          self.report(line, format!("`core_gateway` から遷移 `{name}` を再公開できません（`WS-LINT-010 (a')`）"));
        }
        if let Some(form) = domain_crate_escape(&item.tree, &[]) {
          self.report(line, format!("`core_gateway` から `{form}` を再公開できません（`WS-LINT-010 (a')`）"));
        }
      }
      return;
    }
    for name in transition_names_in_use(&item.tree) {
      self.report_transition(line, &name);
    }
    for name in renamed_aggregates_in_use(&item.tree) {
      self.report(
        line,
        format!("集約 `{name}` の改名 import は `WS-LINT-010` の検査をすり抜けます。元の名前で import してください"),
      );
    }
    if let Some(form) = domain_crate_escape(&item.tree, &[]) {
      self.report(
        line,
        format!("`{form}` は遷移名の検査をすり抜けます。`worksteal_domain` の項目は名前を明示して import してください"),
      );
    }
  }

  fn check_type_alias(&mut self, item: &ItemType) {
    let line = item.type_token.span().start().line;
    let Some(aggregate) = aggregate_in_type(&item.ty) else { return };
    if !self.in_gateway() {
      self.report(
        line,
        format!("集約 `{aggregate}` を含む `type` 別名は `core_gateway` の外で作れません（`WS-LINT-010`）"),
      );
    } else if self.leaks(&item.vis) {
      self.report(
        line,
        format!("`core_gateway` から集約 `{aggregate}` への公開 `type` 別名を作れません（`WS-LINT-010 (a')`）"),
      );
    }
  }

  /// Inside the gateway, a non-private signature must not take or return `&mut` to an aggregate.
  fn check_signature(&mut self, vis_leaks: bool, sig: &Signature) {
    if !self.in_gateway() || !vis_leaks {
      return;
    }
    let inputs = sig.inputs.iter().filter_map(|arg| match arg {
      | syn::FnArg::Typed(t) => Some(&*t.ty),
      | syn::FnArg::Receiver(_) => None,
    });
    let output = match &sig.output {
      | ReturnType::Type(_, ty) => Some(&**ty),
      | ReturnType::Default => None,
    };
    for ty in inputs.chain(output) {
      if let Some(aggregate) = mut_aggregate_in_type(ty) {
        self.report(
          sig.ident.span().start().line,
          format!(
            "`core_gateway` の公開関数 `{}` は集約 `{aggregate}` への `&mut` を受け渡せません（`WS-LINT-010 (a')`）",
            sig.ident
          ),
        );
      }
    }
  }

  fn check_fields(&mut self, fields: &Fields) {
    if !self.in_gateway() {
      return;
    }
    for field in fields {
      if self.leaks(&field.vis)
        && let Some(aggregate) = mut_aggregate_in_type(&field.ty)
      {
        self.report(
          field.ty.span().start().line,
          format!("`core_gateway` の公開フィールドに集約 `{aggregate}` への `&mut` を置けません（`WS-LINT-010 (a')`）"),
        );
      }
    }
  }

  fn check_impl(&mut self, block: &ItemImpl) {
    for item in &block.items {
      if let ImplItem::Fn(f) = item {
        let leaks = block.trait_.is_some() || self.leaks(&f.vis);
        self.check_signature(leaks, &f.sig);
      }
    }
  }

  /// `#[path = "…core_gateway…"] mod x;` outside the gateway would lint the file as if it were inside.
  fn check_mod_path(&mut self, item: &ItemMod) {
    if self.in_gateway() {
      return;
    }
    for attr in &item.attrs {
      if let Meta::NameValue(nv) = &attr.meta
        && nv.path.is_ident("path")
        && let Expr::Lit(lit) = &nv.value
        && let Lit::Str(value) = &lit.lit
        && value.value().contains("core_gateway")
      {
        self.report(
          attr.span().start().line,
          format!("`core_gateway` の外から `#[path = \"{}\"]` で許可パスのファイルを読み込めません", value.value()),
        );
      }
    }
  }

  fn check_item(&mut self, item: &Item) {
    match item {
      | Item::Use(u) => self.check_use(u),
      | Item::Type(t) => self.check_type_alias(t),
      | Item::Fn(f) => {
        let leaks = self.leaks(&f.vis);
        self.check_signature(leaks, &f.sig);
      },
      | Item::Impl(i) => self.check_impl(i),
      | Item::Struct(s) => self.check_fields(&s.fields),
      | Item::Enum(e) => e.variants.iter().for_each(|v| self.check_fields(&v.fields)),
      | Item::Mod(m) => self.check_mod_path(m),
      | Item::ExternCrate(e) if !self.in_gateway() && e.ident == DOMAIN_CRATE && e.rename.is_some() => {
        self.report(
          e.extern_token.span().start().line,
          "`extern crate worksteal_domain as …` の改名は遷移名の検査をすり抜けます".to_string(),
        );
      },
      | _ => {},
    }
  }

  fn check_path_call(&mut self, line: usize, owner: Option<&str>, last: &str) {
    if TRANSITION_FUNCTIONS.contains(&last) {
      self.report_transition(line, last);
      return;
    }
    let Some(owner) = owner else { return };
    if TRANSITION_METHODS.contains(&last) {
      self.report_transition(line, &format!("{owner}::{last}"));
    } else if last == "new" && CONFINED_AGGREGATES.contains(&owner) {
      self.report(line, format!("集約 `{owner}` は `core_gateway` の外で構築できません（`{owner}::new`）"));
    }
  }
}

impl<'ast> Visit<'ast> for ConfinementVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    let prev = self.in_test_scope;
    if let Item::Mod(item_mod) = item {
      self.in_test_scope |= has_cfg_test_attr(&item_mod.attrs);
    }
    if !self.in_test_scope {
      self.check_item(item);
    }
    visit::visit_item(self, item);
    self.in_test_scope = prev;
  }

  fn visit_expr_path(&mut self, node: &'ast ExprPath) {
    if self.active() {
      let line = node.path.span().start().line;
      let segments: Vec<String> = node.path.segments.iter().map(|s| s.ident.to_string()).collect();
      let qself_owner = node.qself.as_ref().and_then(|q| last_type_segment(&q.ty));
      match (qself_owner, segments.as_slice()) {
        | (Some(owner), [.., last]) => self.check_path_call(line, Some(owner.as_str()), last),
        | (None, [.., owner, last]) => self.check_path_call(line, Some(owner.as_str()), last),
        | _ => {},
      }
    }
    visit::visit_expr_path(self, node);
  }

  fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
    let name = node.method.to_string();
    if self.active() && TRANSITION_METHODS.contains(&name.as_str()) {
      self.report_transition(node.method.span().start().line, &format!(".{name}()"));
    }
    visit::visit_expr_method_call(self, node);
  }

  fn visit_expr_struct(&mut self, node: &'ast ExprStruct) {
    if self.active()
      && let Some(last) = node.path.segments.last()
      && CONFINED_AGGREGATES.contains(&last.ident.to_string().as_str())
    {
      self.report(
        node.path.span().start().line,
        format!("集約 `{}` は `core_gateway` の外で構造体リテラルから構築できません", last.ident),
      );
    }
    visit::visit_expr_struct(self, node);
  }

  fn visit_type_reference(&mut self, node: &'ast TypeReference) {
    if self.active()
      && node.mutability.is_some()
      && let Some(aggregate) = aggregate_in_type(&node.elem)
    {
      self.report(
        node.and_token.span().start().line,
        format!("集約 `{aggregate}` への `&mut` は `core_gateway` の外で持てません。`&` で読むか `GatewayCommand` を使ってください"),
      );
    }
    visit::visit_type_reference(self, node);
  }

  /// Expression-like macro bodies (`println!`, `format!`, `vec![a, b]`, `assert_eq!`, `write!` …) are parsed as a
  /// comma-separated expression list and visited like ordinary code. Bodies that do not parse are skipped.
  fn visit_macro(&mut self, node: &'ast Macro) {
    if let Ok(exprs) = node.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
      for expr in &exprs {
        self.visit_expr(expr);
      }
    }
    visit::visit_macro(self, node);
  }
}

fn last_type_segment(ty: &Type) -> Option<String> {
  match ty {
    | Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
    | Type::Paren(p) => last_type_segment(&p.elem),
    | Type::Group(g) => last_type_segment(&g.elem),
    | _ => None,
  }
}

/// Returns a confined aggregate named anywhere inside `ty`: path segments, generic arguments, references, slices,
/// arrays, tuples, pointers and parentheses.
fn aggregate_in_type(ty: &Type) -> Option<String> {
  match ty {
    | Type::Path(p) => {
      if let Some(found) = p.qself.as_ref().and_then(|q| aggregate_in_type(&q.ty)) {
        return Some(found);
      }
      p.path.segments.iter().find_map(|segment| {
        let name = segment.ident.to_string();
        if CONFINED_AGGREGATES.contains(&name.as_str()) {
          return Some(name);
        }
        let PathArguments::AngleBracketed(args) = &segment.arguments else { return None };
        args.args.iter().find_map(|arg| match arg {
          | GenericArgument::Type(inner) => aggregate_in_type(inner),
          | _ => None,
        })
      })
    },
    | Type::Reference(r) => aggregate_in_type(&r.elem),
    | Type::Paren(p) => aggregate_in_type(&p.elem),
    | Type::Group(g) => aggregate_in_type(&g.elem),
    | Type::Slice(s) => aggregate_in_type(&s.elem),
    | Type::Array(a) => aggregate_in_type(&a.elem),
    | Type::Ptr(p) => aggregate_in_type(&p.elem),
    | Type::Tuple(t) => t.elems.iter().find_map(aggregate_in_type),
    | _ => None,
  }
}

/// Returns an aggregate reached through a `&mut` anywhere inside `ty`.
fn mut_aggregate_in_type(ty: &Type) -> Option<String> {
  match ty {
    | Type::Reference(r) if r.mutability.is_some() => aggregate_in_type(&r.elem),
    | Type::Reference(r) => mut_aggregate_in_type(&r.elem),
    | Type::Path(p) => p.path.segments.iter().find_map(|segment| {
      let PathArguments::AngleBracketed(args) = &segment.arguments else { return None };
      args.args.iter().find_map(|arg| match arg {
        | GenericArgument::Type(inner) => mut_aggregate_in_type(inner),
        | _ => None,
      })
    }),
    | Type::Paren(p) => mut_aggregate_in_type(&p.elem),
    | Type::Group(g) => mut_aggregate_in_type(&g.elem),
    | Type::Slice(s) => mut_aggregate_in_type(&s.elem),
    | Type::Array(a) => mut_aggregate_in_type(&a.elem),
    | Type::Tuple(t) => t.elems.iter().find_map(mut_aggregate_in_type),
    | _ => None,
  }
}

/// Collects every transition name imported by `tree`, whatever the prefix and including renames.
fn transition_names_in_use(tree: &UseTree) -> Vec<String> {
  match tree {
    | UseTree::Path(p) => transition_names_in_use(&p.tree),
    | UseTree::Name(n) => transition_name(&n.ident.to_string()),
    | UseTree::Rename(r) => transition_name(&r.ident.to_string()),
    | UseTree::Group(g) => g.items.iter().flat_map(transition_names_in_use).collect(),
    | UseTree::Glob(_) => Vec::new(),
  }
}

fn transition_name(ident: &str) -> Vec<String> {
  if TRANSITION_FUNCTIONS.contains(&ident) || TRANSITION_METHODS.contains(&ident) {
    vec![ident.to_string()]
  } else {
    Vec::new()
  }
}

/// Collects aggregates imported under another name (`use worksteal_domain::{RepoPool as P}`).
fn renamed_aggregates_in_use(tree: &UseTree) -> Vec<String> {
  match tree {
    | UseTree::Path(p) => renamed_aggregates_in_use(&p.tree),
    | UseTree::Rename(r) if CONFINED_AGGREGATES.contains(&r.ident.to_string().as_str()) && r.rename != r.ident => {
      vec![r.ident.to_string()]
    },
    | UseTree::Group(g) => g.items.iter().flat_map(renamed_aggregates_in_use).collect(),
    | UseTree::Name(_) | UseTree::Rename(_) | UseTree::Glob(_) => Vec::new(),
  }
}

/// Finds a glob import from `worksteal_domain` or a rename of the crate itself (`as` / `{self as …}`).
fn domain_crate_escape(tree: &UseTree, prefix: &[String]) -> Option<String> {
  let from_domain = prefix.first().is_some_and(|first| first == DOMAIN_CRATE);
  match tree {
    | UseTree::Path(p) => {
      let mut next = prefix.to_vec();
      next.push(p.ident.to_string());
      domain_crate_escape(&p.tree, &next)
    },
    | UseTree::Glob(_) if from_domain => Some(format!("use {}::*", prefix.join("::"))),
    | UseTree::Rename(r) if is_domain_crate_rename(prefix, &r.ident.to_string()) => {
      Some(format!("use {DOMAIN_CRATE} as {}", r.rename))
    },
    | UseTree::Group(g) => g.items.iter().find_map(|sub| domain_crate_escape(sub, prefix)),
    | UseTree::Name(_) | UseTree::Rename(_) | UseTree::Glob(_) => None,
  }
}

fn is_domain_crate_rename(prefix: &[String], ident: &str) -> bool {
  (prefix.is_empty() && ident == DOMAIN_CRATE) || (prefix == [DOMAIN_CRATE] && ident == "self")
}
