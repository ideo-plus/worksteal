//! launchd の plist（設計書 §4.6、`plutil -lint` で実測した雛形）。値はすべて XML エスケープする。
//!
//! `ExitTimeOut` は 90 秒にする。`SIGTERM` を受けたデーモンは停止の計画（25 秒）で次の段・配送・起動命令を
//! 始めないが、OS 上で実行中の外部コマンド 1 回は孤立ワーカーを作らないよう止めずに終わりを待つ（RR46-003、
//! 単一同期サブプロセス境界）。90 秒は、副作用のある `orca`・`git` の 1 呼び出しの最悪値（60 秒）＋停止の計画
//! 25 秒＋余裕 5 秒で決めた（REV47-008）。読み取りだけの `gh`（`polling.timeout_sec`、上限 300 秒）の 1 呼び出し
//! 中に止めると 90 秒を超えて launchd が `SIGKILL` を送りうるが、`gh` は孤立ワーカーを作らない。
//! 秘密（`webhook.secret_env`・`polling.token_env` の値）は書かない。`HOME` などの利用者の環境も写さない
//! （launchd が利用者のドメインのジョブに与える）。`PATH` は `--path` で必ず受ける（REV47-012）。

/// launchd のラベル。
pub(crate) const LABEL: &str = "jp.ideo-plus.worksteal";

/// 停止の上限（秒）：停止の計画 25 秒＋副作用のある外部コマンド（`orca`・`git`）1 回の上限 60 秒＋余裕 5 秒。
pub(crate) const EXIT_TIMEOUT_SECS: u32 = 90;

/// plist の本文。`binary`・`config`・`work_dir`・`path` は呼び手が検証した値。
pub fn render_launchd_plist(binary: &str, config: &str, work_dir: &str, path: &str) -> String {
  let (binary, config, path) = (escape(binary), escape(config), escape(path));
  let work_dir = escape(work_dir.trim_end_matches('/'));
  format!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{binary}</string><string>daemon</string><string>--config</string><string>{config}</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>ExitTimeOut</key><integer>{EXIT_TIMEOUT_SECS}</integer>
  <key>ProcessType</key><string>Background</string>
  <key>WorkingDirectory</key><string>{work_dir}</string>
  <key>StandardOutPath</key><string>{work_dir}/logs/stdout.log</string>
  <key>StandardErrorPath</key><string>{work_dir}/logs/stderr.log</string>
  <key>Umask</key><integer>63</integer>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key><string>{path}</string>
    <key>LANG</key><string>C.UTF-8</string>
  </dict>
</dict>
</plist>
"
  )
}

/// XML の 5 つの特殊文字を実体参照にする。
fn escape(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  for ch in text.chars() {
    match ch {
      | '&' => out.push_str("&amp;"),
      | '<' => out.push_str("&lt;"),
      | '>' => out.push_str("&gt;"),
      | '"' => out.push_str("&quot;"),
      | '\'' => out.push_str("&apos;"),
      | c => out.push(c),
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::{escape, render_launchd_plist};

  #[test]
  fn escapes_the_five_xml_specials() {
    assert_eq!(escape("a&b<c>d\"e'f"), "a&amp;b&lt;c&gt;d&quot;e&apos;f");
  }

  #[test]
  fn values_land_escaped_in_their_places() {
    let plist = render_launchd_plist("/opt/w<s>/worksteal", "/etc/ws&co.yaml", "/var/ws/", "/usr/bin:/bin");
    assert!(plist.contains("<string>/opt/w&lt;s&gt;/worksteal</string><string>daemon</string>"));
    assert!(plist.contains("<string>--config</string><string>/etc/ws&amp;co.yaml</string>"));
    assert!(plist.contains("<key>WorkingDirectory</key><string>/var/ws</string>"));
    assert!(plist.contains("<key>StandardErrorPath</key><string>/var/ws/logs/stderr.log</string>"));
    assert!(plist.contains("<key>Umask</key><integer>63</integer>"));
    assert!(plist.contains("<key>ExitTimeOut</key><integer>90</integer>"));
    assert!(!plist.contains("HOME"));
  }
}
