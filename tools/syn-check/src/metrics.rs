//! McCabe cyclomatic complexity and Sonar cognitive complexity calculation.

use syn::visit::{self, Visit};
use syn::{BinOp, Expr, ImplItemFn, ItemFn, TraitItemFn};
use syn_check_judge::complexity::{ComplexityStatus, ComplexityThresholds, judge_complexity};

use crate::model::{FileMetrics, FunctionMetrics, Violation};

/// Default complexity limits enforced by `syn-check`.
pub const DEFAULT_COMPLEXITY_THRESHOLDS: ComplexityThresholds =
  ComplexityThresholds { max_cyclomatic: 15, max_cognitive: 20 };

/// Evaluates computed `FileMetrics` against `thresholds` via `syn_check_judge::complexity`
/// and appends violations for any function exceeding cyclomatic or cognitive limits.
pub fn check_complexity_violations(metrics: &FileMetrics, thresholds: ComplexityThresholds, out: &mut Vec<Violation>) {
  for func in &metrics.functions {
    let status = judge_complexity(func.cyclomatic, func.cognitive, thresholds);
    let message = match status {
      | ComplexityStatus::Ok => continue,
      | ComplexityStatus::CyclomaticExceeded => format!(
        "function `{}` McCabe cyclomatic complexity {} exceeds limit {}",
        func.name, func.cyclomatic, thresholds.max_cyclomatic
      ),
      | ComplexityStatus::CognitiveExceeded => format!(
        "function `{}` Sonar cognitive complexity {} exceeds limit {}",
        func.name, func.cognitive, thresholds.max_cognitive
      ),
      | ComplexityStatus::BothExceeded => format!(
        "function `{}` exceeds both complexity limits (cyclomatic {}/{}, cognitive {}/{})",
        func.name, func.cyclomatic, thresholds.max_cyclomatic, func.cognitive, thresholds.max_cognitive
      ),
    };
    out.push(Violation { file: metrics.file.clone(), line: func.line, rule: "complexity".to_string(), message });
  }
}

/// Computes complexity metrics for all functions and methods in a parsed `syn::File`.
pub fn compute_file_metrics(file_path: &str, syntax: &syn::File) -> FileMetrics {
  let mut collector = FileMetricsCollector { functions: Vec::new() };
  collector.visit_file(syntax);

  let mut max_cyclomatic = 0u32;
  let mut max_cognitive = 0u32;
  for func in &collector.functions {
    if func.cyclomatic > max_cyclomatic {
      max_cyclomatic = func.cyclomatic;
    }
    if func.cognitive > max_cognitive {
      max_cognitive = func.cognitive;
    }
  }

  FileMetrics { file: file_path.to_string(), max_cyclomatic, max_cognitive, functions: collector.functions }
}

struct FileMetricsCollector {
  functions: Vec<FunctionMetrics>,
}

impl FileMetricsCollector {
  fn record_block(&mut self, name: String, line: usize, block: &syn::Block) {
    let mut visitor = FnComplexityVisitor { cyclomatic: 1, cognitive: 0, nesting: 0 };
    visitor.visit_block(block);
    self.functions.push(FunctionMetrics { name, line, cyclomatic: visitor.cyclomatic, cognitive: visitor.cognitive });
  }
}

impl<'ast> Visit<'ast> for FileMetricsCollector {
  fn visit_item_fn(&mut self, node: &'ast ItemFn) {
    let line = node.sig.ident.span().start().line;
    self.record_block(node.sig.ident.to_string(), line, &node.block);
    visit::visit_item_fn(self, node);
  }

  fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
    let line = node.sig.ident.span().start().line;
    self.record_block(node.sig.ident.to_string(), line, &node.block);
    visit::visit_impl_item_fn(self, node);
  }

  fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
    if let Some(block) = &node.default {
      let line = node.sig.ident.span().start().line;
      self.record_block(node.sig.ident.to_string(), line, block);
    }
    visit::visit_trait_item_fn(self, node);
  }
}

struct FnComplexityVisitor {
  cyclomatic: u32,
  cognitive: u32,
  nesting: u32,
}

impl<'ast> Visit<'ast> for FnComplexityVisitor {
  fn visit_expr(&mut self, expr: &'ast Expr) {
    match expr {
      | Expr::If(expr_if) => {
        self.cyclomatic = self.cyclomatic.saturating_add(1);
        self.cognitive = self.cognitive.saturating_add(1 + self.nesting);
        self.visit_expr(&expr_if.cond);
        self.nesting = self.nesting.saturating_add(1);
        self.visit_block(&expr_if.then_branch);
        self.nesting = self.nesting.saturating_sub(1);
        if let Some((_, else_branch)) = &expr_if.else_branch {
          self.cognitive = self.cognitive.saturating_add(1);
          self.visit_expr(else_branch);
        }
      },
      | Expr::Match(expr_match) => {
        self.cognitive = self.cognitive.saturating_add(1 + self.nesting);
        self.visit_expr(&expr_match.expr);
        self.nesting = self.nesting.saturating_add(1);
        for arm in &expr_match.arms {
          self.cyclomatic = self.cyclomatic.saturating_add(1);
          if let Some((_, guard)) = &arm.guard {
            self.cyclomatic = self.cyclomatic.saturating_add(1);
            self.cognitive = self.cognitive.saturating_add(1);
            self.visit_expr(guard);
          }
          self.visit_expr(&arm.body);
        }
        self.nesting = self.nesting.saturating_sub(1);
      },
      | Expr::While(expr_while) => {
        self.cyclomatic = self.cyclomatic.saturating_add(1);
        self.cognitive = self.cognitive.saturating_add(1 + self.nesting);
        self.visit_expr(&expr_while.cond);
        self.nesting = self.nesting.saturating_add(1);
        self.visit_block(&expr_while.body);
        self.nesting = self.nesting.saturating_sub(1);
      },
      | Expr::ForLoop(expr_for) => {
        self.cyclomatic = self.cyclomatic.saturating_add(1);
        self.cognitive = self.cognitive.saturating_add(1 + self.nesting);
        self.visit_expr(&expr_for.expr);
        self.nesting = self.nesting.saturating_add(1);
        self.visit_block(&expr_for.body);
        self.nesting = self.nesting.saturating_sub(1);
      },
      | Expr::Loop(expr_loop) => {
        self.cyclomatic = self.cyclomatic.saturating_add(1);
        self.cognitive = self.cognitive.saturating_add(1 + self.nesting);
        self.nesting = self.nesting.saturating_add(1);
        self.visit_block(&expr_loop.body);
        self.nesting = self.nesting.saturating_sub(1);
      },
      | Expr::Binary(expr_bin) => {
        if matches!(expr_bin.op, BinOp::And(_) | BinOp::Or(_)) {
          self.cyclomatic = self.cyclomatic.saturating_add(1);
          self.cognitive = self.cognitive.saturating_add(1);
        }
        visit::visit_expr_binary(self, expr_bin);
      },
      | Expr::Try(expr_try) => {
        self.cyclomatic = self.cyclomatic.saturating_add(1);
        visit::visit_expr_try(self, expr_try);
      },
      | Expr::Closure(expr_closure) => {
        self.nesting = self.nesting.saturating_add(1);
        self.visit_expr(&expr_closure.body);
        self.nesting = self.nesting.saturating_sub(1);
      },
      | _ => visit::visit_expr(self, expr),
    }
  }
}
