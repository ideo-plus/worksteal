//! 受信口のスレッド（制御ソケット・Webhook・`/metrics`）。どれも 1 接続ずつ逐次に処理し、ループとは `mpsc` だけで話す。

use std::io;
use std::net::{SocketAddr, TcpStream};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError, TrySendError};
use std::thread;
use std::time::Duration;

use super::{ControlTicket, LoopMessage, ShutdownPlan};
use crate::{
  ClockPort, ControlErrorCode, ControlFrame, ControlRequest, ControlResponse, ControlSocketServer, LocalWebhookServer,
  MetricsHttpServer, WebhookDelivery,
};

/// 受け付けに続けて失敗したときに間を空ける時間。
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// 停止を知らせた後に `accept` を起こす相手。
#[derive(Debug, Clone)]
enum Wake {
  Tcp(SocketAddr),
  Unix(PathBuf),
}

impl Wake {
  fn poke(&self) {
    match self {
      | Self::Tcp(addr) => drop(TcpStream::connect_timeout(addr, Duration::from_millis(500))),
      | Self::Unix(path) => drop(UnixStream::connect(path)),
    }
  }
}

/// 受信口へ停止を知らせる口（シグナルのスレッドへ渡し、停止の要求を受けたらすぐ新規の受付を閉じる）。
#[derive(Debug, Clone, Default)]
pub struct ListenerCloser {
  stops: Vec<(Sender<()>, Wake)>,
}

impl ListenerCloser {
  /// 停止を知らせ、`accept` で待つスレッドを起こす（何度呼んでもよい）。
  pub fn close(&self) {
    for (stop, wake) in &self.stops {
      let _ = stop.send(());
      wake.poke();
    }
  }
}

/// 起動した受信口のスレッド。`stop` で受付を止め、期限まで終了を待つ。
#[derive(Debug)]
pub struct ListenerSet {
  stops: Vec<(Sender<()>, Wake)>,
  done: Receiver<&'static str>,
  done_sender: Sender<&'static str>,
}

impl ListenerSet {
  /// 空の組。
  pub fn new() -> Self {
    let (done_sender, done) = mpsc::channel();
    Self { stops: Vec::new(), done, done_sender }
  }

  /// 停止を知らせる口。
  pub fn closer(&self) -> ListenerCloser {
    ListenerCloser { stops: self.stops.clone() }
  }

  /// 起動中のスレッドの数。
  pub fn len(&self) -> usize {
    self.stops.len()
  }

  /// 1 つも起動していないか。
  pub fn is_empty(&self) -> bool {
    self.stops.is_empty()
  }

  /// 制御ソケットのスレッドを起動する。要求はループへ送り、応答を `REPLY_DEADLINE` まで待つ。
  pub fn spawn_control(&mut self, server: ControlSocketServer, inbox: SyncSender<LoopMessage>) -> io::Result<()> {
    let wake = Wake::Unix(server.path().as_path().to_path_buf());
    let failures = inbox.clone();
    let serve = move |server: &ControlSocketServer| server.serve_one(|decoded| route_control(decoded, &inbox));
    let finish = |server: ControlSocketServer| {
      let _ = server.remove();
    };
    self.spawn("control", server, wake, (serve, failures), finish)
  }

  /// Webhook のスレッドを起動する。受付結果を数え、検証を通った配送をループへ渡す。
  pub fn spawn_webhook<C: ClockPort + Send + 'static>(
    &mut self,
    server: LocalWebhookServer<C>,
    deliveries: Receiver<WebhookDelivery>,
    inbox: SyncSender<LoopMessage>,
  ) -> io::Result<()> {
    let wake = Wake::Tcp(server.local_addr()?);
    let failures = inbox.clone();
    let serve = move |server: &LocalWebhookServer<C>| {
      let status = server.serve_one_reporting()?;
      if let Some(result) = status.and_then(webhook_result) {
        let _ = inbox.try_send(LoopMessage::WebhookResult(result));
      }
      while let Ok(delivery) = deliveries.try_recv() {
        if inbox.send(LoopMessage::Webhook(delivery)).is_err() {
          break;
        }
      }
      Ok(())
    };
    self.spawn("webhook", server, wake, (serve, failures), drop)
  }

  /// `/metrics` のスレッドを起動する。描画はループに頼み、期限内に答えがなければ 503。
  pub fn spawn_metrics(&mut self, server: MetricsHttpServer, inbox: SyncSender<LoopMessage>) -> io::Result<()> {
    let wake = Wake::Tcp(server.local_addr()?);
    let failures = inbox.clone();
    let serve = move |server: &MetricsHttpServer| {
      server.serve_one(|| {
        let (reply, answer) = mpsc::sync_channel(1);
        inbox.try_send(LoopMessage::Metrics { reply }).ok()?;
        answer.recv_timeout(ControlFrame::REPLY_DEADLINE).ok()
      })
    };
    self.spawn("metrics", server, wake, (serve, failures), drop)
  }

  /// 受付のスレッドを起動する。受け付けの失敗が始まったら 1 回だけループへ知らせる（ログはループが書く）。
  fn spawn<L, S, F>(
    &mut self,
    name: &'static str,
    listener: L,
    wake: Wake,
    (mut serve, failures): (S, SyncSender<LoopMessage>),
    finish: F,
  ) -> io::Result<()>
  where
    L: Send + 'static,
    S: FnMut(&L) -> io::Result<()> + Send + 'static,
    F: FnOnce(L) + Send + 'static,
  {
    let (stop_sender, stop) = mpsc::channel::<()>();
    let done = self.done_sender.clone();
    thread::Builder::new().name(format!("worksteal-{name}")).spawn(move || {
      let mut failing = false;
      while matches!(stop.try_recv(), Err(TryRecvError::Empty)) {
        let failed = serve(&listener).is_err();
        if failed && !failing {
          let _ = failures.try_send(LoopMessage::ListenerFailed(name));
        }
        failing = failed;
        if failed {
          thread::sleep(ACCEPT_BACKOFF);
        }
      }
      finish(listener);
      let _ = done.send(name);
    })?;
    self.stops.push((stop_sender, wake));
    Ok(())
  }

  /// 受付を止める：停止を知らせ、`accept` を起こし、期限まで終了を待つ。全部止まれば `true`。
  pub fn stop(self, plan: &ShutdownPlan) -> bool {
    let expected = self.stops.len();
    self.closer().close();
    drop(self.done_sender);
    (0..expected).all(|_| self.done.recv_timeout(plan.remaining()).is_ok())
  }
}

impl Default for ListenerSet {
  fn default() -> Self {
    Self::new()
  }
}

fn route_control(
  decoded: Result<ControlRequest, (Option<String>, ControlErrorCode)>,
  inbox: &SyncSender<LoopMessage>,
) -> ControlResponse {
  let request = match decoded {
    | Ok(request) => request,
    | Err((id, code)) => return ControlResponse::error(id, code),
  };
  let id = Some(request.id.clone());
  let (reply, answer) = mpsc::sync_channel(1);
  let ticket = ControlTicket::new(ControlFrame::REPLY_DEADLINE);
  match inbox.try_send(LoopMessage::Control { request, reply, ticket: ticket.clone() }) {
    | Ok(()) => match answer.recv_timeout(ticket.remaining()) {
      | Ok(response) => response,
      | Err(RecvTimeoutError::Timeout) if ticket.abandon() => ControlResponse::error(id, ControlErrorCode::Timeout),
      | Err(RecvTimeoutError::Timeout) => {
        answer.recv().unwrap_or_else(|_| ControlResponse::error(id, ControlErrorCode::ShuttingDown))
      },
      | Err(RecvTimeoutError::Disconnected) => ControlResponse::error(id, ControlErrorCode::ShuttingDown),
    },
    | Err(TrySendError::Full(_)) => ControlResponse::error(id, ControlErrorCode::Busy),
    | Err(TrySendError::Disconnected(_)) => ControlResponse::error(id, ControlErrorCode::ShuttingDown),
  }
}

/// 応答のステータスを `worksteal_webhook_requests_total` の `result` にする。202 は数えない（核が新規の受理を
/// `accepted`、重複を `duplicate`、対象外を `ignored` として排他に数える。REV46-010）。
const fn webhook_result(status: u16) -> Option<&'static str> {
  match status {
    | 401 => Some("bad_signature"),
    | 413 => Some("too_large"),
    | 503 => Some("busy"),
    | 400..=499 | 501 => Some("bad_request"),
    | _ => None,
  }
}
