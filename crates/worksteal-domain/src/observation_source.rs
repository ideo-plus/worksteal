//! GitHub 観測イベントの取得経路。

/// `GitHubObservation` の発生元種別。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationSource {
  /// ローカル Webhook 受信口からのイベント。
  Webhook,
  /// 定期 GraphQL ポーリングによるリコンシリエーション結果。
  GraphQlPoll,
}
