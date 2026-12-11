//! Prometheus `/metrics`（手書きのテキスト形式。ラベルは固定の列挙と設定済みの `repo` だけ）。

mod metric_family;
mod metrics_http_server;
mod metrics_snapshot;
mod prometheus_text;

pub use metric_family::MetricFamily;
pub use metrics_http_server::MetricsHttpServer;
pub use metrics_snapshot::MetricsSnapshot;
pub use prometheus_text::{PROMETHEUS_CONTENT_TYPE, render_prometheus};
