//! `WS-LINT-010` (`core_state_confinement`): only `worksteal-runtime`'s `core_gateway` may mutate or build domain
//! aggregates.
//!
//! Outside the allowed path, Shell production code must not import or call the public domain transitions, must not
//! call the transition methods with distinctive names, must not hold `&mut` to a domain aggregate, and must not build
//! one. Inside the allowed path, the transitions and aggregates must not leak back out through re-exports or type
//! aliases. The name sets are public so that the drift test can compare them with `worksteal-domain`.

use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{ExprMethodCall, ExprPath, ExprStruct, Item, ItemType, ItemUse, Type, TypeReference, UseTree, Visibility};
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
const ALLOWED_FILE: &str = "worksteal-runtime/src/core_gateway.rs";
const ALLOWED_DIR: &str = "worksteal-runtime/src/core_gateway/";

/// Runs `WS-LINT-010` on Shell (`worksteal-runtime` / `worksteal-cli`) production code.
pub fn check_core_confinement(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  if !matches!(infer_layer(file_path), CrateLayer::Runtime | CrateLayer::Cli) || is_test_file_path(file_path) {
    return;
  }
  let normalized = file_path.replace('\\', "/");
  let in_gateway = normalized.contains(ALLOWED_FILE) || normalized.contains(ALLOWED_DIR);
  let mut visitor = ConfinementVisitor { file_path, in_gateway, in_test_scope: false, out };
  visitor.visit_file(syntax);
}

struct ConfinementVisitor<'a> {
  file_path: &'a str,
  in_gateway: bool,
  in_test_scope: bool,
  out: &'a mut Vec<Violation>,
}

impl ConfinementVisitor<'_> {
  fn active(&self) -> bool {
    !self.in_test_scope && !self.in_gateway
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
    let exported = !matches!(item.vis, Visibility::Inherited);
    if self.in_gateway {
      if exported {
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
    if let Some(form) = domain_crate_escape(&item.tree, &[]) {
      self.report(
        line,
        format!("`{form}` は遷移名の検査をすり抜けます。`worksteal_domain` の項目は名前を明示して import してください"),
      );
    }
  }

  fn check_type_alias(&mut self, item: &ItemType) {
    if !self.in_gateway || matches!(item.vis, Visibility::Inherited) {
      return;
    }
    if let Some(aggregate) = aggregate_in_type(&item.ty) {
      self.report(
        item.type_token.span().start().line,
        format!("`core_gateway` から集約 `{aggregate}` への公開 `type` 別名を作れません（`WS-LINT-010 (a')`）"),
      );
    }
  }
}

impl<'ast> Visit<'ast> for ConfinementVisitor<'_> {
  fn visit_item(&mut self, item: &'ast Item) {
    if let Item::Mod(item_mod) = item {
      let prev = self.in_test_scope;
      self.in_test_scope |= has_cfg_test_attr(&item_mod.attrs);
      visit::visit_item_mod(self, item_mod);
      self.in_test_scope = prev;
      return;
    }
    if !self.in_test_scope {
      match item {
        | Item::Use(u) => self.check_use(u),
        | Item::Type(t) => self.check_type_alias(t),
        | Item::ExternCrate(e) if !self.in_gateway && e.ident == DOMAIN_CRATE && e.rename.is_some() => {
          self.report(
            e.extern_token.span().start().line,
            "`extern crate worksteal_domain as …` の改名は遷移名の検査をすり抜けます".to_string(),
          );
        },
        | _ => {},
      }
    }
    visit::visit_item(self, item);
  }

  fn visit_expr_path(&mut self, node: &'ast ExprPath) {
    let segments: Vec<String> = node.path.segments.iter().map(|s| s.ident.to_string()).collect();
    if self.active() && segments.len() >= 2 {
      let line = node.path.span().start().line;
      let last = segments[segments.len() - 1].as_str();
      let owner = segments[segments.len() - 2].as_str();
      if TRANSITION_FUNCTIONS.contains(&last) {
        self.report_transition(line, last);
      } else if TRANSITION_METHODS.contains(&last) {
        self.report_transition(line, &format!("{owner}::{last}"));
      } else if last == "new" && CONFINED_AGGREGATES.contains(&owner) {
        self.report(line, format!("集約 `{owner}` は `core_gateway` の外で構築できません（`{owner}::new`）"));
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
}

/// Returns the aggregate name when `ty` is a path whose last segment is a confined aggregate.
fn aggregate_in_type(ty: &Type) -> Option<String> {
  let Type::Path(path) = ty else {
    return None;
  };
  let last = path.path.segments.last()?.ident.to_string();
  CONFINED_AGGREGATES.contains(&last.as_str()).then_some(last)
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
