//! Prometheus のテキスト形式と `/metrics` の受信口、構造化ログの 1 行（段 3e-1、設計書 §4.4）。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use worksteal_runtime::{
  LogEvent, LogLevel, LogRecord, LogSink, MetricsHttpServer, MetricsSnapshot, RepoId, TaskUlid, render_prometheus,
};

const NAMES: [&str; 15] = [
  "worksteal_active_workers",
  "worksteal_config_reload_failures_total",
  "worksteal_escalations_total",
  "worksteal_github_poll_failures_total",
  "worksteal_github_rate_limit_remaining",
  "worksteal_host_active_apalache_runs",
  "worksteal_host_active_lean_builds",
  "worksteal_host_kern_num_files_permille",
  "worksteal_host_sample_failures_total",
  "worksteal_outbox_entries",
  "worksteal_queue_depth",
  "worksteal_stale_epoch_rejections_total",
  "worksteal_start_gate_denials_total",
  "worksteal_steals_total",
  "worksteal_webhook_requests_total",
];

#[test]
fn every_series_is_rendered_in_name_order_with_help_and_type() {
  let mut snapshot = MetricsSnapshot::default();
  snapshot.active_workers.insert("acme/alpha".into(), 2);
  snapshot.steals.insert(("acme/alpha".into(), "fast_fail"), 3);
  snapshot.github_rate_limit_remaining = Some(4_200);
  let text = render_prometheus(&snapshot);
  let declared: Vec<&str> =
    text.lines().filter_map(|line| line.strip_prefix("# TYPE ")).filter_map(|l| l.split(' ').next()).collect();
  assert_eq!(declared, NAMES.to_vec(), "all 15 names (7 canonical + 8 proposed) in name order");
  assert_eq!(text.lines().filter(|l| l.starts_with("# HELP ")).count(), 15);
  assert!(text.contains("worksteal_active_workers{repo=\"acme/alpha\"} 2\n"));
  assert!(text.contains("worksteal_steals_total{repo=\"acme/alpha\",reason=\"fast_fail\"} 3\n"));
  assert!(text.contains("worksteal_github_rate_limit_remaining 4200\n"));
  assert!(text.contains("worksteal_webhook_requests_total{result=\"bad_signature\"} 0\n"), "fixed labels start at 0");
  assert!(text.contains("worksteal_outbox_entries{status=\"dead_letter\"} 0\n"));
}

#[test]
fn label_values_are_escaped() {
  let mut snapshot = MetricsSnapshot::default();
  snapshot.active_workers.insert("a\\b\"c\nd".into(), 1);
  let text = render_prometheus(&snapshot);
  assert!(text.contains("worksteal_active_workers{repo=\"a\\\\b\\\"c\\nd\"} 1\n"), "{text}");
}

fn get(addr: SocketAddr, raw: &str) -> String {
  let mut stream = TcpStream::connect(addr).expect("connect");
  stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
  stream.write_all(raw.as_bytes()).expect("send");
  let mut response = String::new();
  stream.read_to_string(&mut response).expect("read");
  response
}

/// `GET /metrics` だけが 200、ほかの経路は 404、`GET` 以外は 405。
#[test]
fn only_get_on_the_metrics_path_is_served() {
  let server = MetricsHttpServer::bind("127.0.0.1:0".parse().expect("addr"), "/metrics").expect("bind");
  let addr = server.local_addr().expect("addr");
  let (done, finished) = mpsc::channel();
  let serving = thread::spawn(move || {
    for _ in 0..3 {
      server.serve_one(|| Some(render_prometheus(&MetricsSnapshot::default()))).expect("serve");
    }
    done.send(()).expect("done");
  });
  let ok = get(addr, "GET /metrics HTTP/1.1\r\nHost: x\r\n\r\n");
  assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "{ok}");
  assert!(ok.contains("Content-Type: text/plain; version=0.0.4; charset=utf-8\r\n"));
  assert!(ok.contains("# TYPE worksteal_active_workers gauge\n"));
  assert!(get(addr, "GET /other HTTP/1.1\r\nHost: x\r\n\r\n").starts_with("HTTP/1.1 404 "));
  let post = get(addr, "POST /metrics HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n");
  assert!(post.starts_with("HTTP/1.1 405 ") && post.contains("Allow: GET\r\n"), "{post}");
  finished.recv_timeout(Duration::from_secs(10)).expect("served three");
  serving.join().expect("join");
}

#[test]
fn metrics_refuse_a_non_loopback_address() {
  assert!(MetricsHttpServer::bind("0.0.0.0:0".parse().expect("addr"), "/metrics").is_err());
}

#[derive(Clone)]
struct Captured(mpsc::Sender<Vec<u8>>);

impl Write for Captured {
  fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
    let _ = self.0.send(buf.to_vec());
    Ok(buf.len())
  }

  fn flush(&mut self) -> std::io::Result<()> {
    Ok(())
  }
}

#[test]
fn log_lines_are_single_json_objects_with_fixed_messages() {
  let (sender, lines) = mpsc::channel();
  let mut sink = LogSink::new(Box::new(Captured(sender)), LogLevel::Info);
  let mut record = LogRecord::new(1_700_000_000_000, LogEvent::ControlRejected).with_code("StaleEpoch");
  record.repo = Some(RepoId::parse("acme/alpha").expect("repo"));
  record.task = Some(TaskUlid::parse("01JF0000000000000000000000").expect("task"));
  record.epoch = Some(7);
  sink.emit(&record);
  sink.emit(&LogRecord::new(1, LogEvent::MaintenanceDone));
  let written: Vec<u8> = lines.try_iter().flatten().collect();
  let text = String::from_utf8(written).expect("utf8");
  assert_eq!(text.lines().count(), 1, "debug events are filtered at info: {text}");
  let value: serde_json::Value = serde_json::from_str(text.trim_end()).expect("json");
  assert_eq!(value["event"], "control_rejected");
  assert_eq!(value["level"], "info");
  assert_eq!(value["code"], "StaleEpoch");
  assert_eq!(value["epoch"], 7);
  assert_eq!(value["msg"], "a control request was rejected");
  let keys: Vec<&str> = value.as_object().expect("object").keys().map(String::as_str).collect();
  assert!(
    keys
      .iter()
      .all(|k| ["ts", "level", "event", "repo", "task", "epoch", "code", "port", "duration_ms", "msg"].contains(k))
  );
}
