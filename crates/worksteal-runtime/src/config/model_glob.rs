//! `forbidden_models` の大文字小文字無視グロブ（依存クレートなしの手書き実装）。
//!
//! 構文は `*`・`?`・`[...]`・`[!...]`・範囲 `a-z`・`\` エスケープ。照合は ASCII の大文字小文字を
//! 同一視し、`*` の後戻りは最後の `*` 1 か所だけを覚える反復型で行う（指数時間にならない）。

use core::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
enum GlobToken {
  Literal(char),
  AnyChar,
  AnySequence,
  Class { negated: bool, ranges: Vec<(char, char)> },
}

impl GlobToken {
  fn matches(&self, c: char) -> bool {
    match self {
      | Self::Literal(expected) => *expected == c,
      | Self::AnyChar => true,
      | Self::AnySequence => false,
      | Self::Class { negated, ranges } => ranges.iter().any(|(lo, hi)| (*lo..=*hi).contains(&c)) != *negated,
    }
  }
}

/// 解析済みのモデル名グロブパターン。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelGlob {
  pattern: String,
  tokens: Vec<GlobToken>,
}

impl ModelGlob {
  /// パターンを解析する。閉じない `[`・空の `[]`・末尾の `\`・逆転した範囲は理由つきで拒否する。
  pub fn parse(pattern: &str) -> Result<Self, String> {
    if pattern.is_empty() {
      return Err("pattern must not be empty".to_string());
    }
    let mut chars = pattern.chars();
    let mut tokens = Vec::new();
    while let Some(c) = chars.next() {
      let token = match c {
        | '*' if tokens.last() == Some(&GlobToken::AnySequence) => continue,
        | '*' => GlobToken::AnySequence,
        | '?' => GlobToken::AnyChar,
        | '\\' => GlobToken::Literal(escaped(&mut chars)?),
        | '[' => parse_class(&mut chars)?,
        | other => GlobToken::Literal(other.to_ascii_lowercase()),
      };
      tokens.push(token);
    }
    Ok(Self { pattern: pattern.to_string(), tokens })
  }

  /// `candidate` が大文字小文字を無視してパターン全体に一致するかを返す。
  pub fn matches(&self, candidate: &str) -> bool {
    let text: Vec<char> = candidate.chars().map(|c| c.to_ascii_lowercase()).collect();
    let (mut p, mut t) = (0, 0);
    let mut backtrack: Option<(usize, usize)> = None;
    while t < text.len() {
      match self.tokens.get(p) {
        | Some(GlobToken::AnySequence) => {
          backtrack = Some((p, t));
          p += 1;
          continue;
        },
        | Some(token) if token.matches(text[t]) => {
          p += 1;
          t += 1;
          continue;
        },
        | _ => {},
      }
      let Some((star, start)) = backtrack else { return false };
      p = star + 1;
      t = start + 1;
      backtrack = Some((star, start + 1));
    }
    self.tokens[p..].iter().all(|token| *token == GlobToken::AnySequence)
  }

  /// 元のパターン文字列を返す。
  pub fn as_str(&self) -> &str {
    &self.pattern
  }
}

impl fmt::Display for ModelGlob {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.pattern)
  }
}

fn escaped(chars: &mut core::str::Chars<'_>) -> Result<char, String> {
  chars.next().map(|c| c.to_ascii_lowercase()).ok_or_else(|| "trailing `\\` escapes nothing".to_string())
}

fn parse_class(chars: &mut core::str::Chars<'_>) -> Result<GlobToken, String> {
  let mut negated = false;
  let mut ranges = Vec::new();
  let mut first = true;
  loop {
    let c = chars.next().ok_or_else(|| "unclosed `[` character class".to_string())?;
    let lo = match c {
      | '!' if first && !negated => {
        negated = true;
        continue;
      },
      | ']' if ranges.is_empty() => return Err("empty `[]` character class".to_string()),
      | ']' => return Ok(GlobToken::Class { negated, ranges }),
      | '\\' => escaped(chars)?,
      | other => other.to_ascii_lowercase(),
    };
    first = false;
    ranges.push(class_item(lo, chars)?);
  }
}

fn class_item(lo: char, chars: &mut core::str::Chars<'_>) -> Result<(char, char), String> {
  let mut lookahead = chars.clone();
  if lookahead.next() != Some('-') || matches!(lookahead.clone().next(), Some(']') | None) {
    return Ok((lo, lo));
  }
  chars.next();
  let hi = match chars.next() {
    | Some('\\') => escaped(chars)?,
    | Some(other) => other.to_ascii_lowercase(),
    | None => return Err("unclosed `[` character class".to_string()),
  };
  if lo > hi {
    return Err(format!("reversed range `{lo}-{hi}`"));
  }
  Ok((lo, hi))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn glob(pattern: &str) -> ModelGlob {
    ModelGlob::parse(pattern).expect("valid pattern")
  }

  #[test]
  fn matches_case_insensitively_with_backtracking() {
    assert!(glob("*high*").matches("gemini-4-neon-HIGH"));
    assert!(glob("*xhigh*").matches("claude-opus-4-6-xhigh"));
    assert!(!glob("*high*").matches("gemini-4-neon-medium"));
    assert!(glob("a*b*c").matches("aXbYbZc"));
    assert!(glob("g?m[a-z]n[!0-9]*").matches("GEMINI-4"));
    assert!(glob("\\*lit").matches("*LIT"));
    assert!(!glob("\\*lit").matches("xlit"));
    assert!(glob("[-a]x").matches("-x"));
  }

  #[test]
  fn worst_case_pair_at_the_size_bound_stays_fast() {
    let pattern = glob(&format!("*{}b", "a".repeat(254)));
    let candidate = "a".repeat(256);
    let started = std::time::Instant::now();
    assert!(!pattern.matches(&candidate));
    let elapsed = started.elapsed();
    assert!(elapsed < std::time::Duration::from_millis(50), "256 x 256 worst case took {elapsed:?}");
  }

  #[test]
  fn rejects_malformed_patterns() {
    for bad in ["", "[abc", "[]", "[!]", "abc\\", "[z-a]", "[a-"] {
      assert!(ModelGlob::parse(bad).is_err(), "{bad} must be rejected");
    }
  }
}
