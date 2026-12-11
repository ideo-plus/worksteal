//! `/metrics` の結合試験：全系列・他経路 404・他メソッド 405・秘密の非露出（ログ・本文・制御応答）。

use worksteal_runtime::{ControlCommand, DaemonExit};

use crate::harness::{Daemon, SECRET, control, http, metrics_text, post_webhook, run_daemon, shutdown};

#[test]
fn metrics_serve_every_series_and_never_expose_the_secret() {
  let daemon = Daemon::new();
  let outcome = run_daemon(&daemon, |endpoints| {
    assert!(post_webhook(endpoints.webhook, "d-1", "ping", b"{}", false).starts_with("HTTP/1.1 401 "));
    let metrics = metrics_text(endpoints.metrics);
    let not_found = http(endpoints.metrics, b"GET /secret HTTP/1.1\r\nHost: x\r\n\r\n");
    let post = http(endpoints.metrics, b"POST /metrics HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
    let status = control(&endpoints, "s", ControlCommand::Status { repo: None }).outcome.expect("status");
    shutdown(&endpoints);
    (metrics, not_found, post, status.to_string())
  });
  assert_eq!(outcome.exit, DaemonExit::Stopped);
  let (metrics, not_found, post, status) = outcome.client;
  assert!(metrics.starts_with("HTTP/1.1 200 OK\r\n"), "{metrics}");
  assert!(metrics.contains("Content-Type: text/plain; version=0.0.4; charset=utf-8\r\n"));
  assert_eq!(metrics.matches("# TYPE worksteal_").count(), 15, "{metrics}");
  assert!(metrics.contains("worksteal_active_workers{repo=\"acme/alpha\"} 0\n"), "{metrics}");
  assert!(metrics.contains("worksteal_host_kern_num_files_permille 100\n"), "the tick sampled the host");
  assert!(not_found.starts_with("HTTP/1.1 404 "), "{not_found}");
  assert!(post.starts_with("HTTP/1.1 405 ") && post.contains("Allow: GET"), "{post}");
  for surface in [&metrics, &status, &outcome.log] {
    assert!(!surface.contains(SECRET), "the webhook secret never leaves the process");
    assert!(!surface.contains("/tmp/"), "no absolute paths in metrics, control answers, or logs");
  }
}
