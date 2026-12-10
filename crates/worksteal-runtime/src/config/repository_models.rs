//! `repositories[].allowed_agents`・`allowed_models`・`forbidden_models` の読み取りと禁止モデル照合。
//!
//! グロブ照合は `O(パターン長 × モデル名長)` なので、要素長と件数に上限を設けて最悪時間を抑える。

use super::mapping_reader::MappingReader;
use super::validation_context::ValidationContext;
use super::{ConfigErrorCode, ModelGlob};

/// `allowed_models`・`forbidden_models` の各要素の最大バイト数。
pub(crate) const MAX_MODEL_ENTRY_BYTES: usize = 256;
/// `allowed_models`・`forbidden_models` の最大件数。
pub(crate) const MAX_MODEL_ENTRIES: usize = 64;

/// `(allowed_agents, allowed_models, forbidden_models)`。
pub(crate) type Models = (Vec<String>, Vec<String>, Vec<ModelGlob>);

/// エージェント・モデルの許可と禁止を読み、許可モデルが禁止パターンに一致しないことを検証する。
pub(crate) fn read_models(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<Models> {
  let allowed_agents = repo.text_list(ctx, "allowed_agents", None, 1);
  let allowed_models =
    repo.text_list(ctx, "allowed_models", None, 1).filter(|m| within_bounds(ctx, repo, "allowed_models", m));
  let forbidden_models = read_forbidden_models(ctx, repo);
  let permitted = match (&allowed_models, &forbidden_models) {
    | (Some(allowed), Some((globs, _))) => models_permitted(ctx, repo, allowed, globs),
    | _ => true,
  };
  let (allowed_models, (forbidden_models, all_globs_valid)) = (allowed_models?, forbidden_models?);
  (permitted && all_globs_valid).then_some(())?;
  Some((allowed_agents?, allowed_models, forbidden_models))
}

fn within_bounds(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>, key: &str, values: &[String]) -> bool {
  let path = repo.path(key);
  let mut within = true;
  if values.len() > MAX_MODEL_ENTRIES {
    within = false;
    let message = format!("`{key}` has {} entries; at most {MAX_MODEL_ENTRIES} are allowed", values.len());
    ctx.reject(ConfigErrorCode::OutOfRange, path.clone(), message);
  }
  for (i, value) in values.iter().enumerate() {
    if value.len() > MAX_MODEL_ENTRY_BYTES {
      within = false;
      let message = format!("entry is {} bytes; at most {MAX_MODEL_ENTRY_BYTES} bytes are allowed", value.len());
      ctx.reject(ConfigErrorCode::OutOfRange, path.index(i), message);
    }
  }
  within
}

/// 禁止パターンを解析し、`(解析できたグロブ, 全件が有効か)` を返す。不正なグロブがあっても、
/// 残りのグロブで `allowed_models` との照合を続けられるようにする。
fn read_forbidden_models(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<(Vec<ModelGlob>, bool)> {
  let patterns = repo.text_list_with(ctx, "forbidden_models", Some(&[]), 0, true)?;
  if !within_bounds(ctx, repo, "forbidden_models", &patterns) {
    return None;
  }
  let path = repo.path("forbidden_models");
  let mut globs = Vec::with_capacity(patterns.len());
  for (i, pattern) in patterns.iter().enumerate() {
    match ModelGlob::parse(pattern) {
      | Ok(glob) => globs.push(glob),
      | Err(reason) => ctx.reject(ConfigErrorCode::InvalidGlob, path.index(i), format!("`{pattern}`: {reason}")),
    }
  }
  let all_valid = globs.len() == patterns.len();
  Some((globs, all_valid))
}

fn models_permitted(
  ctx: &mut ValidationContext<'_>,
  repo: &MappingReader<'_>,
  allowed: &[String],
  forbidden: &[ModelGlob],
) -> bool {
  let path = repo.path("allowed_models");
  let mut permitted = true;
  for (j, model) in allowed.iter().enumerate() {
    if let Some(glob) = forbidden.iter().find(|glob| glob.matches(model)) {
      permitted = false;
      let message = format!("model `{model}` matches forbidden pattern `{glob}`");
      ctx.reject(ConfigErrorCode::ForbiddenModel, path.index(j), message);
    }
  }
  permitted
}
