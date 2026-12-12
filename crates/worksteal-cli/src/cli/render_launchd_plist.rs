//! launchd の plist（設計書 §4.6、`plutil -lint` で実測した雛形）。値はすべて XML エスケープする。
//!
//! 停止猶予はランタイムの `ShutdownPlan` と共有する。
//! 秘密（`webhook.secret_env`・`polling.token_env` の値）は書かない。`HOME` などの利用者の環境も写さない
//! （launchd が利用者のドメインのジョブに与える）。`PATH` は `--path` で必ず受ける（REV47-012）。

/// launchd のラベル。
pub(crate) const LABEL: &str = "jp.ideo-plus.worksteal";

pub(super) fn invalid_xml_char(ch: char) -> bool {
  ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}')
}

/// plist の本文。`binary`・`config`・`work_dir`・`path` は呼び手が検証した値。
pub fn render_launchd_plist(binary: &str, config: &str, work_dir: &str, path: &str) -> String {
  let timeout = worksteal_runtime::ShutdownPlan::LAUNCHD_EXIT_TIMEOUT_SECS;
  let (binary, config, path) = (escape(binary), escape(config), escape(path));
  let prefix = escape(work_dir.trim_end_matches('/'));
  let work_dir = if prefix.is_empty() { "/" } else { &prefix };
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
  <key>ExitTimeOut</key><integer>{timeout}</integer>
  <key>ProcessType</key><string>Background</string>
  <key>WorkingDirectory</key><string>{work_dir}</string>
  <key>StandardOutPath</key><string>{prefix}/logs/stdout.log</string>
  <key>StandardErrorPath</key><string>{prefix}/logs/stderr.log</string>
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
  fn slash_is_a_working_directory_and_a_single_log_path_separator() {
    let plist = render_launchd_plist("/bin/worksteal", "/c.yaml", "/", "/bin");
    assert!(plist.contains("<key>WorkingDirectory</key><string>/</string>"));
    assert!(plist.contains("<key>StandardOutPath</key><string>/logs/stdout.log</string>"));
  }

  #[test]
  fn values_land_escaped_in_their_places() {
    let plist = render_launchd_plist("/opt/w<s>/worksteal", "/etc/ws&co.yaml", "/var/ws/", "/usr/bin:/bin");
    assert!(plist.contains("<string>/opt/w&lt;s&gt;/worksteal</string><string>daemon</string>"));
    assert!(plist.contains("<string>--config</string><string>/etc/ws&amp;co.yaml</string>"));
    assert!(plist.contains("<key>WorkingDirectory</key><string>/var/ws</string>"));
    assert!(plist.contains("<key>StandardErrorPath</key><string>/var/ws/logs/stderr.log</string>"));
    assert!(plist.contains("<key>Umask</key><integer>63</integer>"));
    assert!(plist.contains("<key>ExitTimeOut</key><integer>330</integer>"));
    assert!(!plist.contains("HOME"));
  }
}
