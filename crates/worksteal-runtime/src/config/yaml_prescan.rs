//! `saphyr-parser` のイベント列を 1 回走査し、危険な構文を拒否しながら木を組み立てる。
//!
//! 致命的な違反（構文・サイズ・アンカー/エイリアス・タグ・深さ）は検出した時点で走査を止める。
//! 重複キーは最初の出現を残して違反を記録し、後続の型付き検証へ進む。

use saphyr_parser::{Event, Parser, Span, Tag};

use super::yaml_node::{YamlNode, YamlScalar};
use super::{ConfigErrorCode, ConfigReport, ConfigViolation, FieldPath};

/// 受け付ける入力の最大バイト数（1 MiB）。
pub(crate) const MAX_INPUT_BYTES: usize = 1_048_576;
/// 写像・配列の最大ネスト深さ。
pub(crate) const MAX_DEPTH: usize = 32;
/// 文書全体の最大ノード数。
pub(crate) const MAX_NODES: usize = 10_000;

enum Frame {
  Sequence { path: FieldPath, items: Vec<YamlNode> },
  Mapping { path: FieldPath, entries: Vec<(String, YamlNode)>, pending: Option<PendingKey> },
}

struct PendingKey {
  key: String,
  duplicate: bool,
}

struct TreeBuilder {
  stack: Vec<Frame>,
  root: Option<YamlNode>,
  documents: usize,
  nodes: usize,
  duplicates: Vec<ConfigViolation>,
}

/// 入力バイト列を事前走査し、木と非致命的な違反（重複キー）を返す。
pub(crate) fn prescan(input: &[u8]) -> Result<(YamlNode, Vec<ConfigViolation>), ConfigReport> {
  if input.len() > MAX_INPUT_BYTES {
    let message = format!("input is {} bytes; the limit is {MAX_INPUT_BYTES} bytes", input.len());
    return Err(fatal(ConfigErrorCode::TooLarge, FieldPath::root(), message));
  }
  let text = core::str::from_utf8(input)
    .map_err(|e| fatal(ConfigErrorCode::Syntax, FieldPath::root(), format!("input is not valid UTF-8: {e}")))?;
  let mut builder = TreeBuilder { stack: Vec::new(), root: None, documents: 0, nodes: 0, duplicates: Vec::new() };
  for item in Parser::new_from_str(text) {
    let (event, span) = item.map_err(|e| fatal(ConfigErrorCode::Syntax, builder.current_path(), e.to_string()))?;
    builder.accept(event, span).map_err(|violation| ConfigReport::new(vec![violation]))?;
  }
  builder.finish()
}

fn fatal(code: ConfigErrorCode, path: FieldPath, message: String) -> ConfigReport {
  ConfigReport::new(vec![ConfigViolation::new(code, path, message)])
}

fn at(span: Span) -> String {
  format!("line {} column {}", span.start.line(), span.start.col() + 1)
}

impl TreeBuilder {
  fn accept(&mut self, event: Event<'_>, span: Span) -> Result<(), ConfigViolation> {
    match event {
      | Event::DocumentStart(_) => self.start_document(span),
      | Event::Alias(_) => Err(self.violation(ConfigErrorCode::AliasForbidden, span, "YAML aliases are forbidden")),
      | Event::Scalar(text, style, anchor, tag) => {
        self.check_node(anchor, tag.as_deref(), span)?;
        let plain = matches!(style, saphyr_parser::ScalarStyle::Plain);
        self.deliver(YamlNode::Scalar(YamlScalar { text: text.into_owned(), plain }), span)
      },
      | Event::SequenceStart(anchor, tag) => {
        self.check_node(anchor, tag.as_deref(), span)?;
        self.open(span, |path| Frame::Sequence { path, items: Vec::new() })
      },
      | Event::MappingStart(anchor, tag) => {
        self.check_node(anchor, tag.as_deref(), span)?;
        self.open(span, |path| Frame::Mapping { path, entries: Vec::new(), pending: None })
      },
      | Event::SequenceEnd | Event::MappingEnd => self.close(span),
      | Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => Ok(()),
    }
  }

  fn start_document(&mut self, span: Span) -> Result<(), ConfigViolation> {
    self.documents += 1;
    if self.documents > 1 {
      return Err(self.violation(ConfigErrorCode::Syntax, span, "multiple YAML documents are not allowed"));
    }
    Ok(())
  }

  fn check_node(&mut self, anchor: usize, tag: Option<&Tag>, span: Span) -> Result<(), ConfigViolation> {
    if anchor != 0 {
      return Err(self.violation(ConfigErrorCode::AliasForbidden, span, "YAML anchors are forbidden"));
    }
    if let Some(tag) = tag {
      let message = format!("YAML tag `{}{}` is forbidden", tag.handle, tag.suffix);
      return Err(self.violation(ConfigErrorCode::TagForbidden, span, &message));
    }
    self.nodes += 1;
    if self.nodes > MAX_NODES {
      return Err(self.violation(ConfigErrorCode::TooLarge, span, &format!("more than {MAX_NODES} YAML nodes")));
    }
    Ok(())
  }

  fn open(&mut self, span: Span, make: impl FnOnce(FieldPath) -> Frame) -> Result<(), ConfigViolation> {
    if self.stack.len() >= MAX_DEPTH {
      return Err(self.violation(ConfigErrorCode::DepthExceeded, span, &format!("nesting deeper than {MAX_DEPTH}")));
    }
    let path = self.child_path();
    self.stack.push(make(path));
    Ok(())
  }

  fn close(&mut self, span: Span) -> Result<(), ConfigViolation> {
    let node = match self.stack.pop() {
      | Some(Frame::Sequence { items, .. }) => YamlNode::Sequence(items),
      | Some(Frame::Mapping { entries, .. }) => YamlNode::Mapping(entries),
      | None => return Err(self.violation(ConfigErrorCode::Syntax, span, "unbalanced collection end")),
    };
    self.deliver(node, span)
  }

  fn deliver(&mut self, node: YamlNode, span: Span) -> Result<(), ConfigViolation> {
    let Some(frame) = self.stack.last_mut() else {
      self.root = Some(node);
      return Ok(());
    };
    match frame {
      | Frame::Sequence { items, .. } => items.push(node),
      | Frame::Mapping { path, entries, pending } => match pending.take() {
        | Some(PendingKey { key, duplicate: false }) => entries.push((key, node)),
        | Some(PendingKey { duplicate: true, .. }) => {},
        | None => {
          let YamlNode::Scalar(scalar) = node else {
            let path = path.clone();
            return Err(ConfigViolation::new(ConfigErrorCode::Syntax, path, format!("non-scalar key at {}", at(span))));
          };
          let duplicate = entries.iter().any(|(existing, _)| *existing == scalar.text);
          if duplicate {
            let message = format!("duplicate key `{}` at {}", scalar.text, at(span));
            self.duplicates.push(ConfigViolation::new(ConfigErrorCode::DuplicateKey, path.key(&scalar.text), message));
          }
          *pending = Some(PendingKey { key: scalar.text, duplicate });
        },
      },
    }
    Ok(())
  }

  fn current_path(&self) -> FieldPath {
    match self.stack.last() {
      | Some(Frame::Sequence { path, .. } | Frame::Mapping { path, .. }) => path.clone(),
      | None => FieldPath::root(),
    }
  }

  fn child_path(&self) -> FieldPath {
    match self.stack.last() {
      | Some(Frame::Sequence { path, items }) => path.index(items.len()),
      | Some(Frame::Mapping { path, pending: Some(pending), .. }) => path.key(&pending.key),
      | Some(Frame::Mapping { path, .. }) => path.clone(),
      | None => FieldPath::root(),
    }
  }

  fn violation(&self, code: ConfigErrorCode, span: Span, reason: &str) -> ConfigViolation {
    ConfigViolation::new(code, self.child_path(), format!("{reason} (at {})", at(span)))
  }

  fn finish(self) -> Result<(YamlNode, Vec<ConfigViolation>), ConfigReport> {
    match self.root {
      | Some(root @ YamlNode::Mapping(_)) => Ok((root, self.duplicates)),
      | Some(other) => {
        let message = format!("document root must be a mapping, found {}", other.kind_name());
        Err(fatal(ConfigErrorCode::Syntax, FieldPath::root(), message))
      },
      | None => Err(fatal(ConfigErrorCode::Syntax, FieldPath::root(), "document is empty".to_string())),
    }
  }
}
