//! `use_placement` and `rustdoc` rules.

use syn::spanned::Spanned;
use syn::{ImplItem, Item, Visibility};

use crate::model::{Violation, is_test_file_path};
use crate::rules::layout::{has_cfg_test_attr, has_doc_attr};

/// Runs `use_placement` and `rustdoc` across all items in the file.
pub fn check_style_rules(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  let is_test_file = is_test_file_path(file_path);
  check_items_style(file_path, &syntax.items, is_test_file, out);
}

fn check_items_style(file_path: &str, items: &[Item], in_test_scope: bool, out: &mut Vec<Violation>) {
  let mut seen_non_preamble = false;

  for item in items {
    match item {
      | Item::Use(item_use) => {
        if seen_non_preamble {
          out.push(Violation {
            file: file_path.to_string(),
            line: item_use.use_token.span().start().line,
            rule: "use_placement".to_string(),
            message: "`use` statements must appear at the top of the module before item definitions".to_string(),
          });
        }
      },
      | Item::Mod(item_mod) => {
        let mod_is_test = in_test_scope || has_cfg_test_attr(&item_mod.attrs);
        if item_mod.content.is_some() {
          seen_non_preamble = true;
          if let Some((_, sub_items)) = &item_mod.content {
            check_items_style(file_path, sub_items, mod_is_test, out);
          }
        }
      },
      | Item::ExternCrate(_) => {},
      | other => {
        seen_non_preamble = true;
        if !in_test_scope {
          check_item_rustdoc(file_path, other, out);
        }
      },
    }
  }
}

fn check_item_rustdoc(file_path: &str, item: &Item, out: &mut Vec<Violation>) {
  match item {
    | Item::Struct(s) if matches!(s.vis, Visibility::Public(_)) && !has_doc_attr(&s.attrs) => {
      push_rustdoc(file_path, s.ident.span().start().line, &format!("pub struct `{}`", s.ident), out);
    },
    | Item::Enum(e) if matches!(e.vis, Visibility::Public(_)) && !has_doc_attr(&e.attrs) => {
      push_rustdoc(file_path, e.ident.span().start().line, &format!("pub enum `{}`", e.ident), out);
    },
    | Item::Trait(t) if matches!(t.vis, Visibility::Public(_)) && !has_doc_attr(&t.attrs) => {
      push_rustdoc(file_path, t.ident.span().start().line, &format!("pub trait `{}`", t.ident), out);
    },
    | Item::Fn(f) if matches!(f.vis, Visibility::Public(_)) && !has_doc_attr(&f.attrs) => {
      push_rustdoc(file_path, f.sig.ident.span().start().line, &format!("pub fn `{}`", f.sig.ident), out);
    },
    | Item::Type(t) if matches!(t.vis, Visibility::Public(_)) && !has_doc_attr(&t.attrs) => {
      push_rustdoc(file_path, t.ident.span().start().line, &format!("pub type `{}`", t.ident), out);
    },
    | Item::Const(c) if matches!(c.vis, Visibility::Public(_)) && !has_doc_attr(&c.attrs) => {
      push_rustdoc(file_path, c.ident.span().start().line, &format!("pub const `{}`", c.ident), out);
    },
    | Item::Impl(item_impl) if item_impl.trait_.is_none() => {
      for impl_item in &item_impl.items {
        if let ImplItem::Fn(method) = impl_item
          && matches!(method.vis, Visibility::Public(_))
          && !has_doc_attr(&method.attrs)
        {
          push_rustdoc(file_path, method.sig.ident.span().start().line, &format!("pub fn `{}`", method.sig.ident), out);
        }
      }
    },
    | _ => {},
  }
}

fn push_rustdoc(file_path: &str, line: usize, label: &str, out: &mut Vec<Violation>) {
  out.push(Violation {
    file: file_path.to_string(),
    line,
    rule: "rustdoc".to_string(),
    message: format!("{label} is missing a rustdoc comment (`/// ...`)"),
  });
}
