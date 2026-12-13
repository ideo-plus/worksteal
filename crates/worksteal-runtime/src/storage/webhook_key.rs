//! 配送番号の名前空間。異なるリポジトリで同番号を受信してもそれぞれを回収する。
use sha2::{Digest, Sha256};
use worksteal_domain::PrNumber;

use super::StoreError;
use super::column_codec::corrupt;
use crate::{RepoId, WebhookEvent};

/// 取得元のリポジトリと受信した配送番号の組。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct WebhookKey {
  pub repo: Option<RepoId>,
  pub hash: u64,
}

impl WebhookKey {
  pub(crate) fn received(hash: u64, event: &WebhookEvent) -> Self {
    let repo = match event {
      | WebhookEvent::MergeQueue { repo, .. } | WebhookEvent::Reconcile { repo, .. } => Some(repo.clone()),
      | WebhookEvent::Ignored => None,
    };
    Self { repo, hash }
  }

  /// 複数所有 PR を持つ Issue-only 配送から、PR ごとの永続再取得義務キーを導出する。
  pub(crate) fn derived_pr(repo: RepoId, parent_hash: u64, pr: PrNumber) -> Self {
    let mut hasher = Sha256::new();
    hasher.update(b"worksteal-pr-refetch:");
    hasher.update(parent_hash.to_be_bytes());
    hasher.update(pr.get().to_be_bytes());
    let digest = hasher.finalize();
    let hash =
      u64::from_be_bytes([digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7]]);
    Self { repo: Some(repo), hash }
  }
  pub(super) fn encode(&self) -> String {
    format!("{}:{:016x}", self.repo.as_ref().map_or("", RepoId::as_str), self.hash)
  }
  pub(super) fn decode(value: &str) -> Result<Self, StoreError> {
    let invalid = || corrupt("webhook_dedup.delivery_id", value);
    let (repo, hash) = value.rsplit_once(':').ok_or_else(invalid)?;
    let repo = if repo.is_empty() { None } else { Some(RepoId::parse(repo).map_err(|_| invalid())?) };
    let hash = u64::from_str_radix(hash, 16).map_err(|_| invalid())?;
    Ok(Self { repo, hash })
  }
}
