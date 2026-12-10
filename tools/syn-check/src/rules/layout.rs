//! File layout, naming, module wiring, and test placement rules.

use std::path::Path;

use syn::spanned::Spanned;
use syn::{Attribute, Item, UseTree, Visibility};

use crate::model::{Violation, is_test_file_path};

const AMBIGUOUS_TYPE_SUFFIXES: &[&str] = &["Manager", "Helper", "Util", "Utils", "Misc", "Common", "Handler"];
const AMBIGUOUS_FILE_SUFFIXES: &[&str] = &["_manager", "_helper", "_util", "_utils", "_misc", "_common", "_handler"];

/// Runs `mod_file`, `module_examples`, `type_per_file` (`WS-LINT-008`),
/// `tests_location`, `ambiguous_suffix`, and `module_wiring`.
pub fn check_layout_rules(file_path: &str, syntax: &syn::File, out: &mut Vec<Violation>) {
  let is_test_file = is_test_file_path(file_path);
  let path = Path::new(file_path);
  let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
  let file_stem = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");

  // 1. mod_file: forbid `mod.rs`
  if file_name == "mod.rs" {
    out.push(Violation {
      file: file_path.to_string(),
      line: 1,
      rule: "mod_file".to_string(),
      message: "mod.rs is forbidden; use <module_name>.rs instead".to_string(),
    });
  }

  // 2. module_examples: require module-level doc (`//!`) on non-test files and forbid `mod examples` inside src/
  if !is_test_file {
    let has_module_doc = has_doc_attr(&syntax.attrs);
    if !has_module_doc {
      out.push(Violation {
        file: file_path.to_string(),
        line: 1,
        rule: "module_examples".to_string(),
        message: "module file must begin with module-level documentation (`//! ...`)".to_string(),
      });
    }
    for item in &syntax.items {
      if let Item::Mod(item_mod) = item
        && item_mod.ident == "examples"
      {
        out.push(Violation {
          file: file_path.to_string(),
          line: item_mod.ident.span().start().line,
          rule: "module_examples".to_string(),
          message: "inline `mod examples` inside src/ is forbidden; place examples under examples/ or rustdoc"
            .to_string(),
        });
      }
    }
  }

  // 3. ambiguous_suffix on file name
  if !is_test_file {
    for suffix in AMBIGUOUS_FILE_SUFFIXES {
      if file_stem.ends_with(suffix) {
        out.push(Violation {
          file: file_path.to_string(),
          line: 1,
          rule: "ambiguous_suffix".to_string(),
          message: format!("file stem `{file_stem}` uses forbidden ambiguous suffix `{suffix}`"),
        });
      }
    }
  }

  // 4. type_per_file / WS-LINT-008 + ambiguous_suffix on public types + module_wiring + tests_location
  let is_entry_file = file_name == "lib.rs" || file_name == "main.rs";
  let mut public_type_lines: Vec<(String, usize)> = Vec::new();

  check_items_layout(file_path, &syntax.items, is_test_file, false, &mut public_type_lines, out);

  if !is_test_file {
    if is_entry_file {
      for (name, line) in &public_type_lines {
        out.push(Violation {
          file: file_path.to_string(),
          line: *line,
          rule: "type_per_file".to_string(),
          message: format!(
            "WS-LINT-008: `{file_name}` must only wire/re-export modules, not define public type `{name}`"
          ),
        });
      }
    } else if public_type_lines.len() > 1 {
      for (name, line) in public_type_lines.iter().skip(1) {
        out.push(Violation {
          file: file_path.to_string(),
          line: *line,
          rule: "type_per_file".to_string(),
          message: format!(
            "WS-LINT-008: more than one public type in a single file (`{name}`); split into one public type per file"
          ),
        });
      }
    }
  }
}

fn check_items_layout(
  file_path: &str,
  items: &[Item],
  is_test_file: bool,
  in_cfg_test: bool,
  public_type_lines: &mut Vec<(String, usize)>,
  out: &mut Vec<Violation>,
) {
  for item in items {
    match item {
      | Item::Struct(s) if !in_cfg_test => {
        if matches!(s.vis, Visibility::Public(_)) {
          let name = s.ident.to_string();
          let line = s.ident.span().start().line;
          public_type_lines.push((name.clone(), line));
          check_type_suffix(file_path, &name, line, out);
        }
      },
      | Item::Enum(e) if !in_cfg_test => {
        if matches!(e.vis, Visibility::Public(_)) {
          let name = e.ident.to_string();
          let line = e.ident.span().start().line;
          public_type_lines.push((name.clone(), line));
          check_type_suffix(file_path, &name, line, out);
        }
      },
      | Item::Trait(t) if !in_cfg_test => {
        if matches!(t.vis, Visibility::Public(_)) {
          let name = t.ident.to_string();
          let line = t.ident.span().start().line;
          public_type_lines.push((name.clone(), line));
          check_type_suffix(file_path, &name, line, out);
        }
      },
      | Item::Union(u) if !in_cfg_test => {
        if matches!(u.vis, Visibility::Public(_)) {
          let name = u.ident.to_string();
          let line = u.ident.span().start().line;
          public_type_lines.push((name.clone(), line));
          check_type_suffix(file_path, &name, line, out);
        }
      },
      | Item::Use(u) if !in_cfg_test => {
        if matches!(u.vis, Visibility::Public(_)) && use_tree_has_glob(&u.tree) {
          out.push(Violation {
            file: file_path.to_string(),
            line: u.use_token.span().start().line,
            rule: "module_wiring".to_string(),
            message: "wildcard `pub use ...::*` is forbidden; re-export symbols explicitly".to_string(),
          });
        }
      },
      | Item::Fn(f) => {
        if has_test_attr(&f.attrs) && !is_test_file && !in_cfg_test {
          out.push(Violation {
            file: file_path.to_string(),
            line: f.sig.ident.span().start().line,
            rule: "tests_location".to_string(),
            message: format!(
              "`#[test]` function `{}` must live inside `#[cfg(test)] mod tests` or `tests/`",
              f.sig.ident
            ),
          });
        }
      },
      | Item::Mod(m) => {
        let mod_is_test = in_cfg_test || has_cfg_test_attr(&m.attrs);
        if let Some((_, sub_items)) = &m.content {
          check_items_layout(file_path, sub_items, is_test_file, mod_is_test, public_type_lines, out);
        }
      },
      | _ => {},
    }
  }
}

fn check_type_suffix(file_path: &str, name: &str, line: usize, out: &mut Vec<Violation>) {
  for suffix in AMBIGUOUS_TYPE_SUFFIXES {
    if name.ends_with(suffix) && name.len() > suffix.len() {
      out.push(Violation {
        file: file_path.to_string(),
        line,
        rule: "ambiguous_suffix".to_string(),
        message: format!("public type `{name}` uses forbidden ambiguous suffix `{suffix}`"),
      });
    }
  }
}

fn use_tree_has_glob(tree: &UseTree) -> bool {
  match tree {
    | UseTree::Glob(_) => true,
    | UseTree::Path(p) => use_tree_has_glob(&p.tree),
    | UseTree::Group(g) => g.items.iter().any(use_tree_has_glob),
    | UseTree::Name(_) | UseTree::Rename(_) => false,
  }
}

pub fn has_doc_attr(attrs: &[Attribute]) -> bool {
  attrs.iter().any(|attr| attr.path().is_ident("doc"))
}

pub fn has_cfg_test_attr(attrs: &[Attribute]) -> bool {
  attrs.iter().any(|attr| {
    if !attr.path().is_ident("cfg") {
      return false;
    }
    attr.parse_args::<syn::Meta>().is_ok_and(|meta| is_cfg_test_meta(&meta))
  })
}

/// Returns `true` only when a `#[cfg(...)]` predicate strictly requires `test`
/// (i.e. `test` or `all(..., test, ...)` — never `not(test)`, `any(test, ...)`,
/// or `feature = "test_helper"`).
pub fn is_cfg_test_meta(meta: &syn::Meta) -> bool {
  match meta {
    | syn::Meta::Path(path) => path.is_ident("test"),
    | syn::Meta::List(list) if list.path.is_ident("all") => list
      .parse_args_with(syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated)
      .is_ok_and(|nested| nested.iter().any(is_cfg_test_meta)),
    | syn::Meta::List(_) | syn::Meta::NameValue(_) => false,
  }
}

fn has_test_attr(attrs: &[Attribute]) -> bool {
  attrs
    .iter()
    .any(|attr| attr.path().is_ident("test") || attr.path().segments.last().is_some_and(|seg| seg.ident == "test"))
}
