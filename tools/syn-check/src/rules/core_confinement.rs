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
  Attribute, Expr, ExprMethodCall, ExprPath, ExprStruct, Fields, GenericArgument, GenericParam, Generics, ImplItem,
  Item, ItemImpl, ItemMod, ItemType, ItemUse, Lit, Macro, Meta, PathArguments, ReturnType, Signature, Token, Type,
  TypeParamBound, TypeReference, UseTree, Visibility, WherePredicate,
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
  let lexicon = Lexicon::collect(syntax);
  let mut visitor = ConfinementVisitor { file_path, gateway, lexicon, in_test_scope: false, out };
  visitor.visit_file(syntax);
}

/// Where a file sits relative to the allowed path. The match is a separator-aware prefix of the normalized relative
/// path, so a look-alike directory elsewhere (`…/x/worksteal-runtime/src/core_gateway/a.rs`) is not allowed. The CLI
/// passes repository-relative paths (`check_paths_from`); a path it could not make relative stays `Outside`.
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
  lexicon: Lexicon,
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
      | Visibility::Restricted(r) if r.in_token.is_some() => true,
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
        for name in transition_names_in_use(&self.lexicon, &item.tree) {
          self.report(line, format!("`core_gateway` から遷移 `{name}` を再公開できません（`WS-LINT-010 (a')`）"));
        }
        if let Some(form) = domain_crate_escape(&item.tree, &[]) {
          self.report(line, format!("`core_gateway` から `{form}` を再公開できません（`WS-LINT-010 (a')`）"));
        }
      }
      return;
    }
    for name in transition_names_in_use(&self.lexicon, &item.tree) {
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
    let Some(aggregate) = self.lexicon.aggregate_in(&item.ty) else { return };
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
    let lexicon = &self.lexicon;
    let found = inputs
      .chain(output)
      .find_map(|ty| lexicon.mut_aggregate_in(ty))
      .or_else(|| lexicon.mut_aggregate_in_generics(&sig.generics));
    if let Some(aggregate) = found {
      self.report(
        sig.ident.span().start().line,
        format!(
          "`core_gateway` の公開関数 `{}` は集約 `{aggregate}` への `&mut` を受け渡せません（`WS-LINT-010 (a')`）",
          sig.ident
        ),
      );
    }
  }

  /// 外へ見えるフィールドは、所有でも参照でも集約を含めない（外で書き換えた値を戻す経路になる）。
  /// `enum_leaks` は列挙型そのものの可視性（列挙子のフィールドは列挙型と同じだけ見える）。
  fn check_fields(&mut self, fields: &Fields, enum_leaks: Option<bool>) {
    if !self.in_gateway() {
      return;
    }
    for field in fields {
      let leaks = enum_leaks.unwrap_or_else(|| self.leaks(&field.vis));
      if leaks
        && let Some(aggregate) =
          self.lexicon.aggregate_in(&field.ty).or_else(|| self.lexicon.mut_aggregate_in(&field.ty))
      {
        self.report(
          field.ty.span().start().line,
          format!("`core_gateway` の公開フィールドに集約 `{aggregate}` を置けません（`WS-LINT-010 (a')`）"),
        );
      }
    }
  }

  fn check_impl(&mut self, block: &ItemImpl) {
    let deref = block
      .trait_
      .as_ref()
      .and_then(|(_, path, _)| path.segments.last())
      .is_some_and(|segment| segment.ident == "Deref" || segment.ident == "DerefMut");
    if self.in_gateway() && deref {
      for item in &block.items {
        if let ImplItem::Type(target) = item
          && target.ident == "Target"
          && !has_cfg_test_attr(&target.attrs)
          && let Some(aggregate) = self.lexicon.aggregate_in(&target.ty)
        {
          self.report(
            target.ident.span().start().line,
            format!(
              "`core_gateway` で `Target = {aggregate}` の `Deref`/`DerefMut` を実装できません（`WS-LINT-010 (a')`）"
            ),
          );
        }
      }
    }
    for item in &block.items {
      if let ImplItem::Fn(f) = item
        && !has_cfg_test_attr(&f.attrs)
      {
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
      for value in path_attr_values(&attr.meta) {
        if value.contains("core_gateway") {
          self.report(
            attr.span().start().line,
            format!("`core_gateway` の外から `#[path = \"{value}\"]` で許可パスのファイルを読み込めません"),
          );
        }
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
      | Item::Struct(s) => self.check_fields(&s.fields, None),
      | Item::Enum(e) => {
        let leaks = self.leaks(&e.vis);
        e.variants.iter().for_each(|v| self.check_fields(&v.fields, Some(leaks)));
      },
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
    self.in_test_scope |= has_cfg_test_attr(item_attrs(item));
    if !self.in_test_scope {
      self.check_item(item);
    }
    visit::visit_item(self, item);
    self.in_test_scope = prev;
  }

  fn visit_impl_item(&mut self, item: &'ast ImplItem) {
    let prev = self.in_test_scope;
    self.in_test_scope |= has_cfg_test_attr(impl_item_attrs(item));
    visit::visit_impl_item(self, item);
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
      && let Some(aggregate) = self.lexicon.aggregate_in(&node.elem)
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

/// Attributes of the items that can carry `#[cfg(test)]` and hold code this rule inspects.
fn item_attrs(item: &Item) -> &[Attribute] {
  match item {
    | Item::Fn(i) => &i.attrs,
    | Item::Impl(i) => &i.attrs,
    | Item::Struct(i) => &i.attrs,
    | Item::Enum(i) => &i.attrs,
    | Item::Use(i) => &i.attrs,
    | Item::Type(i) => &i.attrs,
    | Item::Mod(i) => &i.attrs,
    | Item::Const(i) => &i.attrs,
    | Item::Static(i) => &i.attrs,
    | Item::Trait(i) => &i.attrs,
    | Item::Macro(i) => &i.attrs,
    | Item::ExternCrate(i) => &i.attrs,
    | _ => &[],
  }
}

fn impl_item_attrs(item: &ImplItem) -> &[Attribute] {
  match item {
    | ImplItem::Fn(i) => &i.attrs,
    | ImplItem::Const(i) => &i.attrs,
    | ImplItem::Type(i) => &i.attrs,
    | ImplItem::Macro(i) => &i.attrs,
    | _ => &[],
  }
}

/// The element type behind a wrapper that neither adds nor removes mutability.
fn element_of(ty: &Type) -> Option<&Type> {
  match ty {
    | Type::Paren(p) => Some(&p.elem),
    | Type::Group(g) => Some(&g.elem),
    | Type::Slice(s) => Some(&s.elem),
    | Type::Array(a) => Some(&a.elem),
    | Type::Ptr(p) => Some(&p.elem),
    | _ => None,
  }
}

/// Traits whose type argument or `Target` is handed out mutably (`DerefMut<Target = RepoPool>`, `AsMut<Task>`).
const MUT_ACCESS_TRAITS: &[&str] = &["DerefMut", "AsMut", "BorrowMut"];

/// File-local names that stand for a confined aggregate or a transition: `type S = SchedulerState;`,
/// `type M<'a> = &'a mut RepoPool;`, `use worksteal_domain::RepoPool as P;`, `use worksteal_domain::enqueue_task as
/// enq;`. Rust resolves `use` and `type` regardless of item order, so the names are collected over the whole file up
/// to a fixpoint before any check runs. Aliases defined in another file are not resolved.
#[derive(Default)]
struct Lexicon {
  /// Alias name and the aggregate it contains.
  aggregates: Vec<(String, String)>,
  /// Alias name and the aggregate it hands out through `&mut` (or a closure / function pointer taking one).
  mut_aggregates: Vec<(String, String)>,
  /// Local names bound to a transition function or method.
  transitions: Vec<String>,
}

impl Lexicon {
  fn collect(syntax: &syn::File) -> Self {
    let mut items = AliasItems::default();
    items.visit_file(syntax);
    let mut lexicon = Self::default();
    loop {
      let before = lexicon.len();
      items.types.iter().for_each(|item| lexicon.learn_type(item));
      items.uses.iter().for_each(|tree| lexicon.learn_use(tree));
      if lexicon.len() == before {
        return lexicon;
      }
    }
  }

  fn len(&self) -> usize {
    self.aggregates.len() + self.mut_aggregates.len() + self.transitions.len()
  }

  fn learn_type(&mut self, item: &ItemType) {
    let name = item.ident.to_string();
    if let Some(aggregate) = self.aggregate_in(&item.ty) {
      insert_pair(&mut self.aggregates, &name, aggregate);
    }
    if let Some(aggregate) = self.mut_aggregate_in(&item.ty) {
      insert_pair(&mut self.mut_aggregates, &name, aggregate);
    }
  }

  fn learn_use(&mut self, tree: &UseTree) {
    for (source, local) in use_bindings(tree) {
      if source == local {
        continue;
      }
      if let Some(aggregate) = self.aggregate_named(&source) {
        insert_pair(&mut self.aggregates, &local, aggregate);
      }
      if let Some(aggregate) = lookup(&self.mut_aggregates, &source) {
        insert_pair(&mut self.mut_aggregates, &local, aggregate);
      }
      if self.is_transition(&source) && !self.transitions.contains(&local) {
        self.transitions.push(local);
      }
    }
  }

  fn is_transition(&self, name: &str) -> bool {
    TRANSITION_FUNCTIONS.contains(&name)
      || TRANSITION_METHODS.contains(&name)
      || self.transitions.iter().any(|t| t == name)
  }

  fn aggregate_named(&self, name: &str) -> Option<String> {
    if CONFINED_AGGREGATES.contains(&name) { Some(name.to_string()) } else { lookup(&self.aggregates, name) }
  }

  /// Returns a confined aggregate named anywhere inside `ty`: path segments (aggregates and their local aliases),
  /// generic arguments, references, slices, arrays, tuples, pointers and parentheses.
  fn aggregate_in(&self, ty: &Type) -> Option<String> {
    match ty {
      | Type::Path(p) => {
        if let Some(found) = p.qself.as_ref().and_then(|q| self.aggregate_in(&q.ty)) {
          return Some(found);
        }
        p.path.segments.iter().find_map(|segment| {
          if let Some(found) = self.aggregate_named(&segment.ident.to_string()) {
            return Some(found);
          }
          let PathArguments::AngleBracketed(args) = &segment.arguments else { return None };
          args.args.iter().find_map(|arg| match arg {
            | GenericArgument::Type(inner) => self.aggregate_in(inner),
            | _ => None,
          })
        })
      },
      | Type::Reference(r) => self.aggregate_in(&r.elem),
      | Type::Tuple(t) => t.elems.iter().find_map(|elem| self.aggregate_in(elem)),
      | _ => element_of(ty).and_then(|elem| self.aggregate_in(elem)),
    }
  }

  /// Returns an aggregate reached through a `&mut` anywhere inside `ty`, including closure and trait-object bounds
  /// (`impl FnOnce(&mut RepoPool)`, `Box<dyn FnMut(&mut RepoPool)>`), function pointers (`fn(&mut RepoPool)`),
  /// associated-type bindings (`Target = …`) and local aliases that hide one (`type M<'a> = &'a mut RepoPool`).
  fn mut_aggregate_in(&self, ty: &Type) -> Option<String> {
    match ty {
      | Type::Reference(r) if r.mutability.is_some() => {
        self.aggregate_in(&r.elem).or_else(|| self.mut_aggregate_in(&r.elem))
      },
      | Type::Reference(r) => self.mut_aggregate_in(&r.elem),
      | Type::Path(p) => self.mut_aggregate_in_path(&p.path),
      | Type::ImplTrait(t) => self.mut_aggregate_in_bounds(&t.bounds),
      | Type::TraitObject(t) => self.mut_aggregate_in_bounds(&t.bounds),
      | Type::BareFn(f) => f
        .inputs
        .iter()
        .find_map(|arg| self.mut_aggregate_in(&arg.ty))
        .or_else(|| self.mut_aggregate_in_output(&f.output)),
      | Type::Tuple(t) => t.elems.iter().find_map(|elem| self.mut_aggregate_in(elem)),
      | _ => element_of(ty).and_then(|elem| self.mut_aggregate_in(elem)),
    }
  }

  fn mut_aggregate_in_output(&self, output: &ReturnType) -> Option<String> {
    match output {
      | ReturnType::Type(_, ty) => self.mut_aggregate_in(ty),
      | ReturnType::Default => None,
    }
  }

  fn mut_aggregate_in_path(&self, path: &syn::Path) -> Option<String> {
    path.segments.iter().find_map(|segment| {
      if let Some(found) = lookup(&self.mut_aggregates, &segment.ident.to_string()) {
        return Some(found);
      }
      match &segment.arguments {
        | PathArguments::AngleBracketed(args) => {
          let mut_access = MUT_ACCESS_TRAITS.contains(&segment.ident.to_string().as_str());
          args.args.iter().find_map(|arg| self.mut_aggregate_in_argument(arg, mut_access))
        },
        | PathArguments::Parenthesized(args) => args
          .inputs
          .iter()
          .find_map(|ty| self.mut_aggregate_in(ty))
          .or_else(|| self.mut_aggregate_in_output(&args.output)),
        | PathArguments::None => None,
      }
    })
  }

  fn mut_aggregate_in_argument(&self, arg: &GenericArgument, mut_access: bool) -> Option<String> {
    let inner = |ty: &Type| if mut_access { self.aggregate_in(ty) } else { self.mut_aggregate_in(ty) };
    match arg {
      | GenericArgument::Type(ty) => inner(ty).or_else(|| self.mut_aggregate_in(ty)),
      | GenericArgument::AssocType(assoc) => inner(&assoc.ty).or_else(|| self.mut_aggregate_in(&assoc.ty)),
      | GenericArgument::Constraint(constraint) => self.mut_aggregate_in_bounds(&constraint.bounds),
      | _ => None,
    }
  }

  fn mut_aggregate_in_bounds(&self, bounds: &Punctuated<TypeParamBound, Token![+]>) -> Option<String> {
    bounds.iter().find_map(|bound| match bound {
      | TypeParamBound::Trait(trait_bound) => self.mut_aggregate_in_path(&trait_bound.path),
      | _ => None,
    })
  }

  /// Aggregates reached through `&mut` in the type-parameter bounds and `where` clause of a signature.
  fn mut_aggregate_in_generics(&self, generics: &Generics) -> Option<String> {
    let in_params = generics.params.iter().find_map(|param| match param {
      | GenericParam::Type(t) => self.mut_aggregate_in_bounds(&t.bounds),
      | _ => None,
    });
    in_params.or_else(|| {
      generics.where_clause.iter().flat_map(|w| &w.predicates).find_map(|predicate| match predicate {
        | WherePredicate::Type(t) => {
          self.mut_aggregate_in_bounds(&t.bounds).or_else(|| self.mut_aggregate_in(&t.bounded_ty))
        },
        | _ => None,
      })
    })
  }
}

fn lookup(pairs: &[(String, String)], name: &str) -> Option<String> {
  pairs.iter().find(|(alias, _)| alias == name).map(|(_, aggregate)| aggregate.clone())
}

fn insert_pair(pairs: &mut Vec<(String, String)>, name: &str, aggregate: String) {
  if !pairs.iter().any(|(alias, _)| alias == name) {
    pairs.push((name.to_string(), aggregate));
  }
}

/// Every `type` item and `use` tree in the file, nested modules and blocks included.
#[derive(Default)]
struct AliasItems<'ast> {
  types: Vec<&'ast ItemType>,
  uses: Vec<&'ast UseTree>,
}

impl<'ast> Visit<'ast> for AliasItems<'ast> {
  fn visit_item_type(&mut self, node: &'ast ItemType) {
    self.types.push(node);
    visit::visit_item_type(self, node);
  }

  fn visit_item_use(&mut self, node: &'ast ItemUse) {
    self.uses.push(&node.tree);
  }
}

/// `(imported name, local name)` for every leaf of a `use` tree (`a::b` → `(b, b)`, `a::b as c` → `(b, c)`).
fn use_bindings(tree: &UseTree) -> Vec<(String, String)> {
  match tree {
    | UseTree::Path(p) => use_bindings(&p.tree),
    | UseTree::Name(n) => vec![(n.ident.to_string(), n.ident.to_string())],
    | UseTree::Rename(r) => vec![(r.ident.to_string(), r.rename.to_string())],
    | UseTree::Group(g) => g.items.iter().flat_map(use_bindings).collect(),
    | UseTree::Glob(_) => Vec::new(),
  }
}

/// `path = "…"` values of an attribute, including those nested in `cfg_attr(…, path = "…")`.
fn path_attr_values(meta: &Meta) -> Vec<String> {
  match meta {
    | Meta::NameValue(nv) if nv.path.is_ident("path") => match &nv.value {
      | Expr::Lit(lit) => match &lit.lit {
        | Lit::Str(value) => vec![value.value()],
        | _ => Vec::new(),
      },
      | _ => Vec::new(),
    },
    | Meta::List(list) if list.path.is_ident("cfg_attr") => list
      .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
      .map(|nested| nested.iter().skip(1).flat_map(path_attr_values).collect())
      .unwrap_or_default(),
    | _ => Vec::new(),
  }
}

/// Collects every transition name imported by `tree`, whatever the prefix and including renames and local aliases
/// of a transition (`use self::enq as submit` after `use worksteal_domain::enqueue_task as enq`).
fn transition_names_in_use(lexicon: &Lexicon, tree: &UseTree) -> Vec<String> {
  use_bindings(tree).into_iter().map(|(source, _)| source).filter(|source| lexicon.is_transition(source)).collect()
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
