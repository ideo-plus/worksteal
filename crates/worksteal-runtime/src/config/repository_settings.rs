//! `repositories[]` 要素 1 件の検証済み設定。

use worksteal_domain::{DurationSecs, HeartbeatPolicy, MaxWorkers, RetryPolicy};

use super::mapping_reader::{IntSpec, MappingReader};
use super::repository_models::read_models;
use super::repository_policies::{read_heartbeat, read_retry};
use super::repository_set::normalize_path;
use super::validation_context::ValidationContext;
use super::yaml_node::YamlNode;
use super::{ConfigErrorCode, EscalationSettings, FieldPath, ModelGlob, PrioritySettings, WorktreeSettings};

const KEYS: &[&str] = &[
  "repo",
  "orca_repo_id",
  "local_clone_path",
  "lieutenant_bot",
  "max_workers",
  "allowed_agents",
  "allowed_models",
  "forbidden_models",
  "heartbeat",
  "retry",
  "stale_pr_threshold_sec",
  "issue_close_verify_grace_sec",
  "worktree",
  "priority",
  "escalation",
];

/// 1 リポジトリ分のプール定義。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RepositorySettings {
  /// `owner/repo` 形式のリポジトリ名（配列内一意）。
  pub repo: String,
  /// Orca の Repo UUID（配列内一意、再読込不可）。
  pub orca_repo_id: String,
  /// ローカル主クローンのパス（記述どおりの値。字句的に正規化した値で配列内一意、再読込不可）。
  pub local_clone_path: String,
  /// 担当中将の識別子。
  pub lieutenant_bot: String,
  /// 最大同時ワーカー数。
  pub max_workers: MaxWorkers,
  /// 起動を許可するエージェント種別。
  pub allowed_agents: Vec<String>,
  /// 起動を許可するモデル名（`forbidden_models` に一致しない）。
  pub allowed_models: Vec<String>,
  /// 禁止モデルのグロブパターン。
  pub forbidden_models: Vec<ModelGlob>,
  /// 複合ハートビートの評価ポリシー。
  pub heartbeat: HeartbeatPolicy,
  /// リトライ・バックオフポリシー。
  pub retry: RetryPolicy,
  /// 滞留 PR とみなす秒数（`300..=86400`）。
  pub stale_pr_threshold_sec: DurationSecs,
  /// マージ後の Issue クローズ確認の猶予秒数（`0..=3600`）。
  pub issue_close_verify_grace_sec: DurationSecs,
  /// 作業ツリーの設定。
  pub worktree: WorktreeSettings,
  /// ラベルによる優先度・除外の設定。
  pub priority: PrioritySettings,
  /// `Escalated` 時の通知設定。
  pub escalation: EscalationSettings,
}

impl RepositorySettings {
  pub(crate) fn read(ctx: &mut ValidationContext<'_>, node: &YamlNode, path: FieldPath) -> Option<Self> {
    let repo = MappingReader::open(ctx, Some(node), path, KEYS);
    let identity = read_identity(ctx, &repo);
    let max_workers = repo.integer(ctx, "max_workers", IntSpec { min: 1, max: 64, default: None });
    let models = read_models(ctx, &repo);
    let heartbeat = read_heartbeat(ctx, &repo);
    let retry = read_retry(ctx, &repo);
    let stale = repo.integer(ctx, "stale_pr_threshold_sec", IntSpec { min: 300, max: 86_400, default: Some(3600) });
    let grace = repo.integer(ctx, "issue_close_verify_grace_sec", IntSpec { min: 0, max: 3600, default: Some(120) });
    let worktree = WorktreeSettings::read(ctx, &repo);
    let priority = PrioritySettings::read(ctx, &repo);
    let lieutenant = identity.as_ref().map(|identity| identity.lieutenant_bot.as_str());
    let escalation = EscalationSettings::read(ctx, &repo, lieutenant);
    let (identity, (allowed_agents, allowed_models, forbidden_models)) = (identity?, models?);
    Some(Self {
      repo: identity.repo,
      orca_repo_id: identity.orca_repo_id,
      local_clone_path: identity.local_clone_path,
      lieutenant_bot: identity.lieutenant_bot,
      max_workers: MaxWorkers::new(u16::try_from(max_workers?).ok()?).ok()?,
      allowed_agents,
      allowed_models,
      forbidden_models,
      heartbeat: heartbeat?,
      retry: retry?,
      stale_pr_threshold_sec: DurationSecs::new(stale?),
      issue_close_verify_grace_sec: DurationSecs::new(grace?),
      worktree: worktree?,
      priority: priority?,
      escalation: escalation?,
    })
  }
}

struct Identity {
  repo: String,
  orca_repo_id: String,
  local_clone_path: String,
  lieutenant_bot: String,
}

fn read_identity(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>) -> Option<Identity> {
  let name = repo.text(ctx, "repo", None, false).filter(|name| check_format(ctx, repo, "repo", is_owner_repo(name)));
  let orca_repo_id = repo
    .text(ctx, "orca_repo_id", None, false)
    .filter(|id| check_format(ctx, repo, "orca_repo_id", !id.chars().any(char::is_whitespace)));
  let local_clone_path = repo.text(ctx, "local_clone_path", None, false).filter(|raw| {
    let normalized = normalize_path(raw);
    ctx.normalize(&repo.path("local_clone_path"), format!("{normalized:?}"));
    let valid = !normalized.is_empty();
    check_format(ctx, repo, "local_clone_path", valid);
    valid
  });
  let lieutenant_bot = repo.text(ctx, "lieutenant_bot", None, false);
  Some(Identity {
    repo: name?,
    orca_repo_id: orca_repo_id?,
    local_clone_path: local_clone_path?,
    lieutenant_bot: lieutenant_bot?,
  })
}

fn check_format(ctx: &mut ValidationContext<'_>, repo: &MappingReader<'_>, key: &str, valid: bool) -> bool {
  if !valid {
    let message = match key {
      | "repo" => "must be `owner/repo` using [A-Za-z0-9._-]",
      | "local_clone_path" => "must not normalize to an empty path",
      | _ => "must not contain whitespace",
    };
    ctx.reject(ConfigErrorCode::InvalidFormat, repo.path(key), message);
  }
  valid
}

fn is_owner_repo(name: &str) -> bool {
  let part_ok = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
  name.split_once('/').is_some_and(|(owner, repo)| part_ok(owner) && part_ok(repo))
}
