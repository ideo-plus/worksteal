//! `launchd-plist` の出力：macOS では `plutil -lint` が通り、どの環境でも XML の整形式・エスケープ・`Umask 63`・
//! `ExitTimeOut`（RR46-003）を満たし、秘密も利用者の環境（`HOME`）も書かない。`--path` は必須で、制御文字を含む
//! 値は拒否する（REV47-003・REV47-012）。

use std::process::Command;

use crate::support::{BIN, Scratch, code, run, stdout};

/// 利用者の場所に依らない、引数として渡すだけのバイナリのパス。
const BINARY: &str = "/opt/worksteal/bin/worksteal";
/// plist の `PATH`。
const PLIST_PATH: &str = "/opt/homebrew/bin:/usr/bin:/bin";

fn plist_for(dir: &Scratch, work_dir: &str) -> String {
  let config = dir.join("c&<x>.yaml");
  std::fs::write(&config, format!("daemon:\n  work_dir: {work_dir}\nwebhook:\n  secret_env: WS_SECRET\n"))
    .expect("config");
  let output =
    run(dir, &["launchd-plist", "--config", &config.display().to_string(), "--binary", BINARY, "--path", PLIST_PATH]);
  assert_eq!(code(&output), 0);
  stdout(&output)
}

/// 要素の開きと閉じの釣り合い・実体参照の正しさ・裸の `<`・`&` がないことを確かめる。
fn assert_well_formed(xml: &str) {
  let mut stack: Vec<String> = Vec::new();
  let mut rest = xml;
  while let Some(start) = rest.find('<') {
    let text = &rest[..start];
    for (i, _) in text.match_indices('&') {
      let entity = &text[i..text[i..].find(';').map_or(text.len(), |e| i + e + 1)];
      assert!(["&amp;", "&lt;", "&gt;", "&quot;", "&apos;"].contains(&entity), "bad entity {entity}");
    }
    let end = rest[start..].find('>').expect("closed tag") + start;
    let tag = &rest[start + 1..end];
    assert!(!tag.contains('<'), "bare < inside a tag");
    if tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
    } else if let Some(name) = tag.strip_prefix('/') {
      assert_eq!(stack.pop().as_deref(), Some(name), "mismatched </{name}>");
    } else {
      stack.push(tag.split_whitespace().next().expect("name").to_string());
    }
    rest = &rest[end + 1..];
  }
  assert!(stack.is_empty(), "unclosed elements: {stack:?}");
}

#[test]
fn the_plist_is_well_formed_escaped_and_free_of_secrets() {
  let dir = Scratch::new();
  let plist = plist_for(&dir, &dir.join("ws&co").display().to_string());
  for name in ["stdout.log", "stderr.log"] {
    std::fs::File::create(dir.join("ws&co/logs").join(name)).expect("launchd opens logs before it starts the daemon");
  }
  assert_well_formed(&plist);
  assert!(plist.contains("/ws&amp;co</string>"));
  assert!(plist.contains("c&amp;&lt;x&gt;.yaml</string>"));
  assert!(plist.contains("<key>Umask</key><integer>63</integer>"));
  assert!(plist.contains("<key>ExitTimeOut</key><integer>330</integer>"));
  assert!(plist.contains("<key>Label</key><string>jp.ideo-plus.worksteal</string>"));
  assert!(plist.contains(&format!("<key>PATH</key><string>{PLIST_PATH}</string>")));
  assert!(!plist.contains("WS_SECRET") && !plist.contains("HOME") && !plist.contains("/Users/"));
  let relative = run(&dir, &["launchd-plist", "--config", "c.yaml", "--binary", BIN, "--path", PLIST_PATH]);
  assert_eq!(code(&relative), 64);
  let config = dir.join("rel.yaml");
  std::fs::write(&config, "daemon:\n  work_dir: rel\n").expect("config");
  let bad = run(&dir, &["launchd-plist", "--config", &config.display().to_string(), "--binary", BIN, "--path", "/bin"]);
  assert_eq!(code(&bad), 2, "a relative work_dir is a configuration error");
}

#[test]
fn a_missing_path_or_control_characters_are_refused() {
  let dir = Scratch::new();
  let config = dir.join("ok.yaml");
  std::fs::write(&config, format!("daemon:\n  work_dir: {}\n", dir.join("w").display())).expect("config");
  let config = config.display().to_string();
  let plist = |args: &[&str]| run(&dir, &[&["launchd-plist"][..], args].concat());
  let positive = plist(&["--config", &config, "--binary", BINARY, "--path", PLIST_PATH]);
  assert_eq!(code(&positive), 0, "the positive control passes");
  assert_eq!(code(&plist(&["--config", &config, "--binary", BINARY])), 64, "--path is required");
  assert_eq!(code(&plist(&["--config", &config, "--binary", BINARY, "--path", ""])), 64, "an empty --path");
  for bad in ["/usr/bin\n<key>X</key>", "/usr/bin\u{1}", "/usr/bin\r", "/usr/bin\t", "/bin\u{fffe}", "/bin\u{ffff}"] {
    let output = plist(&["--config", &config, "--binary", BINARY, "--path", bad]);
    assert_eq!(code(&output), 64, "--path {bad:?}");
    assert!(stdout(&output).is_empty(), "no plist is written for {bad:?}");
  }
  assert_eq!(code(&plist(&["--config", &config, "--binary", "/opt/w\nx", "--path", PLIST_PATH])), 64);
  let newline_dir = dir.join("nl.yaml");
  std::fs::write(&newline_dir, "daemon:\n  work_dir: \"/var/ws\\n<key>X</key>\"\n").expect("config");
  let newline_dir = newline_dir.display().to_string();
  let output = plist(&["--config", &newline_dir, "--binary", BINARY, "--path", PLIST_PATH]);
  assert_eq!(code(&output), 2, "a work_dir with a newline is a configuration error");
  let control_dir = dir.join("cc.yaml");
  std::fs::write(&control_dir, "daemon:\n  work_dir: \"/var/ws\\x01\"\n").expect("config");
  let control_dir = control_dir.display().to_string();
  assert_eq!(code(&plist(&["--config", &control_dir, "--binary", BINARY, "--path", PLIST_PATH])), 2);
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "plutil requires macOS")]
fn plutil_accepts_the_plist_on_macos() {
  let dir = Scratch::new();
  let path = dir.join("jp.ideo-plus.worksteal.plist");
  std::fs::write(&path, plist_for(&dir, &dir.join("ws&co").display().to_string())).expect("plist");
  let lint = Command::new("/usr/bin/plutil").arg("-lint").arg(&path).output().expect("plutil");
  assert_eq!(lint.status.code(), Some(0), "{}", String::from_utf8_lossy(&lint.stdout));
  std::fs::write(
    &path,
    plist_for(&dir, &dir.join("w").display().to_string()).replace("<integer>63</integer>", "<integer>sixty</integer>"),
  )
  .expect("broken");
  let negative = Command::new("/usr/bin/plutil").arg("-lint").arg(&path).output().expect("plutil");
  assert_ne!(negative.status.code(), Some(0), "plutil rejects a broken plist (negative control)");
}
