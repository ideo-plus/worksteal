//! Prometheus `/metrics`（手書きのテキスト形式。ラベルは固定の列挙と設定済みの `repo` だけ）。

mod metrics_snapshot;

pub use metrics_snapshot::MetricsSnapshot;
