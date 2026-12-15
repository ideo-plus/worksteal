# YAML 設定ファイルスキーマ仕様：`worksteal.yaml`

> 言語: [English](config-schema.md) | **日本語**

- 対象ファイル名：`worksteal.yaml`
- 現行スキーマバージョン：`schema_version: 1`
- 対象リポジトリ：`https://github.com/ideo-plus/worksteal`
- 関連 Issue：`https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9`（親 Issue：`https://github.com/ideo-plus/worksteal/issues/1`）
- 上流要求正本：[docs/spec/srs.md](../spec/srs.md)
- ドメイン設計：[docs/design/domain-and-crates.md](domain-and-crates.md)

---

## 1. 設計原則

1. **宣言的単一構成**：1 デーモンで管理する全リポジトリのプール定義、スロット上限、許可モデル、複合ハートビート、リトライ／バックオフ、Webhook・ポーリング、およびホスト資源上限を `worksteal.yaml` に宣言的に記述する（`REQ-WS-031`）。
2. **未知キーの厳格拒否（`deny_unknown_fields`）**：タイポによる設定の黙殺を防ぐため、スキーマに定義されていない未知キーはすべてエラーとする。
3. **秘密情報の平文記載禁止**：トークンや Webhook 共有シークレットの値は `worksteal.yaml` に書かず、参照先の環境変数名（例：`secret_env: WORKSTEAL_WEBHOOK_SECRET`）のみを記述する。
4. **境界での型変換**：YAML 上の小数（`max_kern_num_files_ratio` 等）は `worksteal-runtime` の設定パーサ境界で検証し、Functional Core へ渡す前に整数型 `Permille`（`0..=1000`）へ決定論的に変換する。

---

## 2. 全セクション・全フィールド完全仕様

### 2.1 ルートおよび `daemon`

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `schema_version` | integer | 必須 | なし | `1` のみ許可 | 欠落、非整数、`1` 以外 | `REQ-WS-031` |
| `daemon.mode` | string | 任意 | `"launchd"` | `"launchd"` \| `"foreground"` | 列挙外文字列 | `REQ-WS-001` |
| `daemon.work_dir` | string | 必須 | なし | 非空のディレクトリパス。字句的に正規化（重複 `/`・`.`・末尾 `/` を畳む。`..` は畳まない）した値に、長い方の `/worksteal.dry-run.sock`（23 バイト）を足したパスが 103 バイト以下（macOS の `AF_UNIX` 上限。本番の `/worksteal.sock`・`--dry-run` の `/worksteal.dry-run.sock` のどちらも bind できる）。本番モードのデーモン起動時は絶対パスであること（相対パスは `CFG_FORBIDDEN_VALUE`、終了コード `2`）。本番は `worksteal.sock`・`worksteal.lock`、観測モードは `worksteal.observe.sock`・`worksteal.observe.lock`、dry-run は `worksteal.dry-run.sock`・`worksteal.dry-run.lock` を使い、互いに取り合わない。ロックファイルは `flock` で持ち、デーモンの停止後や起動の失敗後も消さずに残す（空のファイルはロックを持たず、次の起動で取り直す）。子作業ツリーは `<work_dir>/worktrees/<orca_repo_id>/` に置く | 空文字、NUL 文字混入、ソケットパスが 103 バイト超（`CFG_SOCKET_PATH_TOO_LONG`） | `REQ-WS-001` |
| `daemon.log_level` | string | 任意 | `"info"` | `"error"` \| `"warn"` \| `"info"` \| `"debug"` \| `"trace"` | 列挙外文字列 | `REQ-WS-030` |
| `daemon.log_format` | string | 任意 | `"json"` | `"json"` \| `"pretty"`。段 3e のデーモンは JSON 1 行に固定で、`"pretty"` は検証を通るが無視する | 列挙外文字列 | `REQ-WS-030` |
| `daemon.effects` | string | 任意 | `"production"` | `"production"` \| `"observe"` \| `"dry_run"`（YAML の値は `dry_run`、CLI の旗は `--dry-run`、ソケットは `worksteal.dry-run.sock`）。CLI の旗（`--observe`・`--dry-run`）と合成し、厳しい方（`dry_run` ＞ `observe` ＞ `production`）を採る。設定が `dry_run` なら、`--observe` を付けても外部を読まない。段階ごとの挙動は §3.1 | 列挙外文字列（`CFG_INVALID_ENUM`） | `REQ-WS-002`, `REQ-WS-038` |
| `daemon.operations_bot` | string | 任意 | なし | 宛先を欠く停止命令の失敗通知を受ける運用先の Orca Bot の名前。1〜64 文字で、`-` で始まらず、空白・制御文字を含まない（送信と同じ規則） | 空文字列、規則違反、文字列以外 | `REQ-WS-020` |
| `daemon.tick_interval_sec` | integer | 任意 | `10` | `1..=300` | `0` 以下、`301` 以上、非整数 | `REQ-WS-001` |

注：停止（`SIGTERM`、`daemon.mode: foreground` の `SIGINT`）の期限は、シグナルを受けた時刻から 25 秒。シグナルのスレッドはまず共有の停止の印を立て、ループの受け口が満杯でもループは原子的な読み取り 1 回で気づく。停止を受けた後は、期限の残りに関係なく、次の段・次の配送・起動命令の未開始の段（子作業ツリーの作成・防護の設置・`start_worker`）を始めない。期限切れ（残り 0）はこれに含まれる。`start_worker` が起動を返した後の記録（`record_start`）と、実行済みの配送の結果を核へ通す確定は打ち切らない（応答を失った起動命令を作らないため）。停止を見た後の最終確定の段では `hold_dispatch` を立て、その確定で期限の来た行は `pending` のまま残す（RRR46-002）。停止の直前の段で `dispatch_due` がすでに `InFlight` にした未実行の行だけは `InFlight` のまま残り、再起動の復旧（`FailedRetry`）で出し直す（試行を 1 回使う。REV47-009）。Orca の冪等印を調べる `task-list` の後、`worker-start` を呼ぶ直前にも停止を確認する。複数ページの照合は次のページを取る前に打ち切れる。照合中の停止では配送回数を消費しない。起動要求送信後に応答を失った配送は最終試行でも打ち切らず、再起動後は新規の起動より先に同じ印を調べる。起動済みの操作については、起動応答（最大 60 秒）とゲート記録（30 秒）を続けて処理し、次の外部操作の前に SQLite へ結果を確定する。生成 plist の `ExitTimeOut` は 330 秒。停止確認を挟まない書き込み段の最長は Git 防護の設置（8 呼び出し × 30 秒）で、これに SQLite のロック待ち上限 60 秒、停止計画 25 秒、余裕 5 秒を加える。この計算は配送の副作用とその確定を対象とする。GitHub の読取ページングやディスク自体の応答停止までに必ず正常終了する時間を表すものではない。

注：`pause` 状態は SQLite WAL（`scheduler_meta.global_paused` および `repo_state.paused`）を単一正本とし、別ファイルによる二重管理は行わない（`REQ-WS-003`, `REQ-WS-033`）。

### 2.2 `global_limits`（グローバルホスト資源上限）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `global_limits.max_kern_num_files_ratio` | number | 任意 | `0.50` | `0.05 <= x <= 0.80`、小数第 3 位以内（境界で厳密に `Permille = round(x * 1000)` の `50..=800` へ変換。小数第 4 位以降の桁は末尾ゼロ（`0.5000`）も含めて拒否する） | `NaN`、`Inf`、`< 0.05`、`> 0.80`、小数第 4 位以下あり、非数値 | `REQ-WS-007` |
| `global_limits.max_concurrent_lean_builds` | integer | 任意 | `1` | `1..=16` | `0` 以下、`17` 以上 | `REQ-WS-007` |
| `global_limits.max_concurrent_apalache_runs` | integer | 任意 | `1` | `1..=16` | `0` 以下、`17` 以上 | `REQ-WS-007` |
| `global_limits.heavy_queue.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-007`, `REQ-WS-015` |
| `global_limits.heavy_queue.binary_path` | string | 任意 | `"heavy-queue"` | `enabled=true` のとき非空 | `enabled=true` で空文字 | `REQ-WS-015` |
| `global_limits.heavy_queue.status_timeout_sec` | integer | 任意 | `5` | `1..=60` | `0` 以下、`61` 以上 | `REQ-WS-015` |

### 2.3 `storage`（永続ストア）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `storage.sqlite_path` | string | 必須 | なし | 非空パス（相対パスの基準は `daemon.work_dir`、親ディレクトリ作成可能） | 空文字、`:memory:` の本番指定 | `REQ-WS-033` |
| `storage.wal_mode` | boolean | 任意 | `true` | `true` のみ許可（`false` は起動拒否） | `false`（クラッシュ耐性要件違反） | `REQ-WS-033` |
| `storage.busy_timeout_ms` | integer | 任意 | `5000` | `100..=60000` | `99` 以下、`60001` 以上 | `REQ-WS-033` |
| `storage.retention_days` | integer | 任意 | `30` | `1..=365` | `0` 以下、`366` 以上 | `REQ-WS-033` |
| `storage.webhook_dedup_ttl_sec` | integer | 任意 | `86400` | `300..=2592000`（`webhook_dedup` 保持 TTL。TTL 経過後の遅延再送も冪等遷移関数が吸収） | `299` 以下、`2592001` 以上 | `REQ-WS-010`, `REQ-WS-033` |
| `storage.snapshot_interval_sec` | integer | 任意 | `300` | `30..=86400` | `29` 以下、`86401` 以上 | `REQ-WS-033` |

### 2.4 `webhook`（ローカル Webhook 受信口）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `webhook.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-010` |
| `webhook.bind_addr` | string | 任意 | `"127.0.0.1"` | ループバック IP（IPv4 `127.0.0.0/8` または IPv6 `::1`）のみ許可。IPv4 射影アドレス（`::ffff:127.0.0.1`）は拒否する | `0.0.0.0` や非ループバック IP（既定拒否） | `REQ-WS-010` |
| `webhook.port` | integer | 任意 | `18765` | `1024..=65535`（`metrics.port` と重複不可） | `1023` 以下、`65536` 以上、ポート衝突 | `REQ-WS-010` |
| `webhook.secret_env` | string | 条件付必須 | なし | `enabled=true` のとき `[A-Z_][A-Z0-9_]*` 形式の環境変数名 | 環境変数名形式違反、生のシークレット直書き、未設定環境変数 | `REQ-WS-010` |
| `webhook.max_body_bytes` | integer | 任意 | `1048576` | `1024..=10485760`（1 KiB〜10 MiB） | 範囲外 | `REQ-WS-010` |
| `webhook.orca_forward_source` | string | 任意 | `"orca-github-events"` | 非空の転送元識別子 | 空文字 | `REQ-WS-010` |

### 2.5 `polling`（定期 GraphQL ポーリング）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `polling.enabled` | boolean | 任意 | `true` | `true` \| `false`（`webhook.enabled=false` かつ `polling.enabled=false` は禁止） | 両観測経路の同時無効化 | `REQ-WS-010` |
| `polling.interval_sec` | integer | 任意 | `60` | `10..=3600` | `9` 以下、`3601` 以上 | `REQ-WS-010` |
| `polling.timeout_sec` | integer | 任意 | `30` | `5..=300` かつ `timeout_sec < interval_sec` | 範囲外、`timeout_sec >= interval_sec` | `REQ-WS-010` |
| `polling.backoff_initial_sec` | integer | 任意 | `15` | `1..=600` | `0` 以下、`601` 以上 | `REQ-WS-010` |
| `polling.backoff_max_sec` | integer | 任意 | `600` | `backoff_initial_sec <= backoff_max_sec <= 3600` | 上限逆転、範囲外 | `REQ-WS-010` |
| `polling.auth_source` | string | 任意 | `"gh_cli"` | `"gh_cli"`（`gh` CLI 資格情報） \| `"token_env"` | 列挙外文字列 | `REQ-WS-010` |
| `polling.token_env` | string | 条件付必須 | なし | `auth_source == "token_env"` のとき `[A-Z_][A-Z0-9_]*` 形式の環境変数名 | 環境変数名形式違反、トークン直書き、未設定環境変数 | `REQ-WS-010` |

リポジトリ 1 件のポーリングに成功するたびに、`info` の構造化ログ `{"event":"poll_completed","repo":…,"issues":<件数>,"pull_requests":<件数>,"duration_ms":…}` を 1 行出す（件数は取得した開いている Issue と PR の数で、0 件でも出す）。失敗は `port: "gh"` の `port_failed` を出し、`worksteal_github_poll_failures_total` を増やす。

### 2.6 `metrics`（Prometheus メトリクス）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `metrics.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-030` |
| `metrics.bind_addr` | string | 任意 | `"127.0.0.1"` | 任意の有効 IPv4 / IPv6 アドレス（既定 `"127.0.0.1"`。LAN・VPN 内の明示アドレス例 `"10.0.1.20"` や `"0.0.0.0"` を含む） | 無効な IP アドレス文字列、空文字 | `REQ-WS-030` |
| `metrics.port` | integer | 任意 | `19108` | `1024..=65535`（`webhook.port` と重複不可） | 範囲外、ポート衝突 | `REQ-WS-030` |
| `metrics.path` | string | 任意 | `"/metrics"` | `/` で始まる非空 ASCII パス | `/` 以外で開始、空白混入 | `REQ-WS-030` |

公開メトリクス名体系（`worksteal_` プレフィックス統一）：
- `worksteal_active_workers{repo}`（Gauge）
- `worksteal_queue_depth{repo,tier}`（Gauge。設定済みの各リポジトリについて 4 つの `tier` を 0 件でも出す。`tier` は snake_case で、制御プロトコルの `priority`（kebab-case）と次のように対応する：`merge_queue_recovery` = `merge-queue-recovery`、`stale_pr_recovery` = `stale-pr-recovery`、`bug_first` = `bug-first`、`normal` = `normal`）
- `worksteal_steals_total{repo,reason}`（Counter）
- `worksteal_stale_epoch_rejections_total{repo}`（Counter）
- `worksteal_escalations_total{repo,reason}`（Counter）
- `worksteal_config_reload_failures_total`（Counter）
- `worksteal_host_kern_num_files_permille`（Gauge）

提案系列（段 3e で追加。ラベル値は固定の列挙と検証済み設定の `repositories[].repo` だけで、タスク ULID・Issue/PR 番号・ワーカー ID・パス・エラー文は使わない）：
- `worksteal_webhook_requests_total{result}`（Counter。`result` は `accepted`・`duplicate`・`ignored`・`bad_signature`・`too_large`・`bad_request`・`busy` で、互いに排他。`accepted` は核が新規に受理した配送、`duplicate` は同じ `X-GitHub-Delivery` の再配送、`ignored` は処理対象外の出来事（`ping` など）。HTTP 202 は前の 3 つのどれか 1 つに数える）
- `worksteal_github_poll_failures_total{repo,kind}`（Counter。`kind` は `unavailable`・`rate_limited`・`malformed`・`rejected`・`incomplete`）
- `worksteal_github_rate_limit_remaining`（Gauge。全系統の最小値。未観測の間は出さない）
- `worksteal_start_gate_denials_total{repo,reason}`（Counter。`reason` は `GateDenial` の 6 値）
- `worksteal_outbox_entries{status}`（Gauge。`status` は Outbox の 6 状態。DB から行数を読めないスクレイプは HTTP 503 で答え、デーモンは止まらない）
- `worksteal_host_active_lean_builds`・`worksteal_host_active_apalache_runs`（Gauge）
- `worksteal_host_sample_failures_total{source}`（Counter。`source` は `sysctl`・`heavy_queue`・`lsof`）

値が 0 の系列の扱い：ラベル値が固定の列挙の系列（`queue_depth`・`webhook_requests_total`・`host_sample_failures_total`・`outbox_entries`）は 0 でも全ラベル値を出し、`active_workers` は設定済みの全リポジトリを出す。出来事ごとにラベルを記録するカウンタ（`steals_total`・`stale_epoch_rejections_total`・`escalations_total`・`start_gate_denials_total`・`github_poll_failures_total`）は、そのラベルの組が初めて増えるまで `# HELP` と `# TYPE` の行だけを出す（系列が無いことは 0 を意味する）。ラベルの無い系列（`config_reload_failures_total`・`host_kern_num_files_permille`・`host_active_lean_builds`・`host_active_apalache_runs`）は常に出し、`github_rate_limit_remaining` は最初に観測するまで出さない。

`metrics.bind_addr` にループバック以外を指定した設定は検証を通るが、段 3e の `/metrics` 受信口は Webhook と同じループバック限定の受信口を使うため、本番モードのデーモンは起動時に `CFG_FORBIDDEN_VALUE`（終了コード `2`、DB・ソケット・Orca に触れる前）で止まる（非ループバック公開は別途設計する）。受信口自身もループバック以外への bind を拒否する（二重の防御）。

`/metrics` の受信口は `GET <metrics.path>` に 200、ほかの経路に 404、`POST` に 405（`Allow: GET`）を返す。`GET`・`POST` 以外のメソッド（`HEAD`・`PUT` など）は受信口が先に 501 で返す。

### 2.7 `repositories[]`（リポジトリ別プール定義）

`repositories` は 1 件以上の要素を持つ配列とする（空配列は拒否）。`repo`（`owner/repo`）の重複を禁止する。

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `repositories[].repo` | string | 必須 | なし | `owner/repo` 形式、配列内一意 | 形式違反、重複リポジトリ | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].orca_repo_id` | string | 必須 | なし | 非空の Orca Repo UUID、配列内一意 | 空文字、空白混入、重複 `orca_repo_id` | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].local_clone_path` | string | 必須 | なし | 非空のローカル主クローンパス（本番モードのデーモン起動時は絶対パスであること。相対パスは `CFG_FORBIDDEN_VALUE`、終了コード `2`）。記述どおりの値を保持し、字句的に正規化した値（`config_hash`・再読込差分・一意性比較に使う）で配列内一意 | 空文字、NUL 文字混入、正規化後に空になるパス（`.`・`./`・`a/..`）、重複 `local_clone_path` | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].lieutenant_bot` | string | 必須 | なし | 非空の担当 Orca Bot 識別子 | 空文字 | `REQ-WS-026` |
| `repositories[].max_workers` | integer | 必須 | なし | `1..=64`（`MaxWorkers`） | `0` 以下、`65` 以上、非整数、`reload` 時の `current_busy_count` 未満への縮小 | `REQ-WS-006`, `REQ-WS-031`, `REQ-WS-032` |
| `repositories[].allowed_agents` | string[] | 必須 | なし | 1 件以上の非空文字列配列（例：`["antigravity"]`）。段 3e のデーモンは 1 つのエージェントで起動するので、本番モードでは全リポジトリの先頭要素が同じであること（違えば起動時・再読込時とも `CFG_INCONSISTENT`） | 空配列、空要素 | `REQ-WS-005` |
| `repositories[].allowed_models` | string[] | 必須 | なし | 1〜64 件、各要素 256 バイト以下、当該リポジトリの `forbidden_models` パターン（大文字小文字無視グロブ照合）に 1 つも一致しないこと | 空配列、65 件以上・257 バイト以上の要素（`CFG_OUT_OF_RANGE`）、`forbidden_models` パターンに一致するモデル混入（`CFG_FORBIDDEN_MODEL`） | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].forbidden_models` | string[] | 任意 | `[]` | 任意の拒否パターン配列（大文字小文字無視グロブ照合。`[]` や任意パターンの指定を許可し、特定モデル名のハードコードは行わない）。64 件以下、各要素 256 バイト以下（照合は `O(パターン長 × モデル名長)` のため上限で最悪時間を抑える） | 空文字列要素、不正なグロブ構文、65 件以上・257 バイト以上の要素（`CFG_OUT_OF_RANGE`） | `REQ-WS-031` |
| `repositories[].heartbeat.inactivity_timeout_sec` | integer | 任意 | `900` | `60..=7200`（既定 15 分） | `59` 以下、`7201` 以上 | `REQ-WS-017` |
| `repositories[].heartbeat.grace_period_sec` | integer | 任意 | `120` | `0..=1800`（既定 2 分） | 負数、`1801` 以上 | `REQ-WS-017` |
| `repositories[].heartbeat.fast_fail_on_quota_429` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-016` |
| `repositories[].heartbeat.fast_fail_on_process_exit` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-016` |
| `repositories[].heartbeat.extend_on_worktree_process` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-015` |
| `repositories[].heartbeat.extend_on_heavy_queue` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-015` |
| `repositories[].retry.max_attempts` | integer | 任意 | `3` | `1..=10`（`RetryLimit`） | `0` 以下、`11` 以上 | `REQ-WS-024` |
| `repositories[].retry.backoff_secs` | integer[] | 任意 | `[30, 120, 300]` | 要素数 `>= max_attempts - 1`（最小 1）、各要素 `1..=86400`、非減少列。`n` 回目失敗（`n < max_attempts`）は `backoff_secs[n - 1]` を参照し、`max_attempts` 回目失敗は即 `Escalated`（既定 `max_attempts=3` では 1 回目 `30s`・2 回目 `120s`・3 回目即 `Escalated`、余剰要素 `300s` は `max_attempts` 引上げ時に利用） | 空配列、`len < max_attempts - 1`、`0` 以下、減少列 | `REQ-WS-024` |
| `repositories[].stale_pr_threshold_sec` | integer | 任意 | `3600` | `300..=86400`（既定 1 時間） | `299` 以下、`86401` 以上 | `REQ-WS-011` |
| `repositories[].issue_close_verify_grace_sec` | integer | 任意 | `120` | `0..=3600`（既定 2 分。PR マージ後に `linked_issues` 全件の `CLOSED` 反映を待ってから閉じ漏れ通知を発行する猶予秒数。定期リコンシリエーション `polling.interval_sec` との整合に用いる） | 負数、`3601` 以上、非整数 | `REQ-WS-037` |
| `repositories[].worktree.unpushed_diff_policy` | string | 任意 | `"handover_or_escalate"` | `"handover_or_escalate"` \| `"escalate_only"` | 列挙外文字列 | `REQ-WS-023` |
| `repositories[].worktree.child_worktree_prefix` | string | 任意 | `"ws-steal"` | `[a-z0-9_-]{1,32}` | パストラバーサル（`..`, `/`）、空文字 | `REQ-WS-021` |
| `repositories[].priority.bug_first_labels` | string[] | 任意 | `["bug", "bug-first", "regression"]` | 非空文字列の配列（複数 Issue タスクでは `linked_issues` 内 1 件でも一致すれば `BugFirst` を継承） | 空要素混入 | `REQ-WS-011`, `REQ-WS-036` |
| `repositories[].priority.severity_labels` | string[] | 任意 | `["severity:critical", "severity:high"]` | 非空文字列の配列 | 空要素混入 | `REQ-WS-011`, `REQ-WS-036` |
| `repositories[].priority.exclude_labels` | string[] | 任意 | `["worksteal:exclude", "blocked:human"]` | 非空文字列の配列 | 空要素混入 | `REQ-WS-009` |
| `repositories[].escalation.target_bot` | string | 任意 | `lieutenant_bot` と同値 | 通知先の Orca Bot の名前。1〜64 文字で、`-` で始まらず、空白・制御文字を含まない（送信と同じ規則。既定値の `lieutenant_bot` にも適用） | 空文字、規則違反 | `REQ-WS-024`, `REQ-WS-026`, `REQ-WS-037` |
| `repositories[].escalation.channel` | string | 任意 | `"orca-mail"` | `"orca-mail"` \| `"stdout"` | 列挙外文字列 | `REQ-WS-023`, `REQ-WS-026` |
| `repositories[].escalation.include_diff_summary` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-023`, `REQ-WS-026` |

- `escalation.channel` が `stdout` のリポジトリでは、引き継げない未 push 差分の通知（SC-018）に元の作業ツリーのパスを載せない。パスは通知の生成時の `escalation.target_bot` 宛ての `orca-mail` 本文にだけ載る。生成後に `escalation.target_bot`・`escalation.channel` を変えた、またはリポジトリを削除した場合、その通知は送らずに保留し、元の値に戻すと 1 回だけ送る（別の宛先・経路へは振り替えない）。Orca が宛先を拒否した（`ok:false`）・応答の形が壊れていた（`ok` を欠くなど）場合は試行を消費せずに、一時的な失敗が上限（10 回）に達した場合も打ち切らずに、300 秒ごとに送り直し、受け付けられた時点で 1 回だけ届く。既定の宛先（`lieutenant_bot`）が送信できない名前なら、違反は `repositories[].lieutenant_bot` を指す。

### 2.8 `orca`（Orca ワーカー起動）

`orca` 節は任意である。省略した場合はすべて既定値を適用する。

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `orca.start_gate_command` | string | 任意 | なし（ゲートなし） | 非空のコマンドパス（本番モードのデーモン起動時は絶対パスであること。相対パスは `CFG_FORBIDDEN_VALUE`、終了コード `2`）。設定時は、エポック発行前（`schedule_next` の前）にリポジトリ単位で起動可否を判定し、終了コード 0 以外はすべて「拒否」として扱う | 空文字、NUL 文字混入、非文字列 | `REQ-WS-001`, `REQ-WS-007` |
| `orca.caller_handle` | string | 任意（本番モードのデーモン起動時は必須） | なし | `orca orchestration` の `--from` に渡す呼び出し元ハンドル。1〜128 バイトの空白を含まない表示可能 ASCII で、先頭が `-` でない。省略した設定は `validate-config` と `--dry-run` では有効だが、本番モードの `daemon` は起動時に `CFG_MISSING_FIELD`（終了コード `2`、DB・ソケット・ポートに触れる前）で止まる | 空文字、空白・制御文字混入、先頭 `-`、129 バイト以上、非文字列 | `REQ-WS-001` |

---

## 3. 起動時および再読込時のエラー仕様

### 3.1 起動時（Fail-First）
- `worksteal` は起動処理の最前段（SQLite オープン、Webhook ポートバインド、および Orca ワーカー操作のすべてより前）で `worksteal.yaml` をパース・検証する（`REQ-WS-031`）。
- 1 件でも違反がある場合、以下の構造化エラーを標準エラーへ出力し、終了コード `2`（設定エラー）で即座に終了する。
  - エラーコード（例：`CFG_UNKNOWN_FIELD`、`CFG_FORBIDDEN_MODEL`、`CFG_OUT_OF_RANGE`、`CFG_DUPLICATE_REPO`。全一覧は §3.3）
  - 違反フィールドパス（例：`repositories[0].allowed_models[1]`）
  - 違反理由と期待される制約
- 複数違反がある場合は可能な限り全違反を一覧出力し、運用者が 1 回で修正できるようにする。
- `worksteal daemon` は違反ごとに `{"event":"startup_failed","code":"CFG_*","path":"<フィールドパス>"}` の JSON 1 行を出す（本番モードの前提の違反、例 `repositories[0].local_clone_path` も同じ）。設定の値や秘密は出さない。
- 本番モードの起動は、設定の検証 → `InstanceLock` → SQLite（スキーマ指紋）→ `orca run-current` → DB の `scheduler_meta.orca_run_id` との照合 → hydrate・`WellFormed` → 受信口の bind の順に進む。DB に Run の記録が無い最初の起動だけ、今の Run を自動で記録する。記録と Run が違えば、配送を始めた未完了の起動命令（`SpawnWorker`・`ResumeWorker` の `in_flight`・`failed_retry`）の有無にかかわらず `{"event":"startup_failed","code":"orca_run_changed","pending_stops":<件数>,"identified_stops":<件数>,"remedy":"worker stops of the recorded run stay suspended while the service is stopped; stop the service (launchctl bootout), run worksteal acknowledge-orca-run --config <path>, then start it again (launchctl bootstrap)"}` を出して終了コード `3` で止まる（REV46-006・REV31-003。`remedy` は固定の文で、パスも値も入れない）。`pending_stops` は記録した Run の一覧で停止の対象を特定する必要がある未処理の停止（`InterruptWorker` の `pending`・`in_flight`・`failed_retry` で dispatch 不明のもの）の件数、`identified_stops` は受け入れで旧 Run の担当を特定済みでまだ終わっていない停止（dispatch と元の Run を持つ未処理の停止）の件数であり、`worksteal doctor` の Fail 文も同じ 2 件数を示す。記録した Run・配送行は書き換えず、時間の経過では切り替えない。
- 副作用の段階（`daemon.effects` と `--observe`・`--dry-run` の合成）：`production` は本番の前提をすべて検査し、上の順で起動する。`observe` と `dry_run` は状態 DB に何も書かない計画の核を使う。DB は読み取り専用で開き、DB のファイルがまだ無いときは空の初期状態から始めて `{"event":"database_absent"}` を出し、DB のファイルを作らない（`storage.sqlite_path` が先の無いシンボリックリンクのとき、主ファイルが無いのに空でない `-wal` があるときは、従来どおり終了コード `3`）。計画の核は観測（新しいタスク、PR・ラベル・クローズの観測、リースの失効）をメモリに取り込むが、割当の判定（割当・スティール・引き継ぎと、引き継ぎに付随するエスカレーション）は構造化ログ `planned_operation` に出すだけで取り込まない。新しく `Assigned` になるタスクも、新しいリースも `epoch` も無い。1 回の巡回で計画するのは、割当とスティールを合わせて、リポジトリごとに高々 1 件とする。取り込んだ遷移（試行上限での失効・即時失敗、制限付き操作の要求）による `Escalated` はメモリに反映し、Issue クローズの猶予の超過は `AwaitingIssueClose` を保つ。これらの遷移が生む担当の Orca Bot への通知は、計画（`planned_operation`）として出すだけで送らない。`planned_operation` は、ドメインのイベントか Outbox 行を含み、同じリポジトリの直前の計画と違うときは `info`、それ以外は `debug` で出す。状態を変える制御要求は `DryRun` で拒否する。`dry_run` は外部の状態を読まず、制御ソケットだけを開き、ホスト資源の標本を採らず（使用 0 とみなす）、周期処理をしない。`observe` は受信口の前提（`metrics.bind_addr` がループバック、`daemon.work_dir` が絶対パス）だけを検査し（`orca.caller_handle` は要らず、読みもしない）、制御ソケットと `/metrics` を開くが Webhook は開かない（永続化しない配送に GitHub へ 202 を返してしまうため）。GitHub をポーリングし、ホスト資源の標本を採り、ワーカーの状態を `orca orchestration worker-show --dispatch=<id> --full --json` だけで読む（`--from` も `run-current` も使わない）。ポートの束は型の上で Orca の書き込み・Git 作業ツリーの操作・通知を持たない。設定の再読込（`SIGHUP` と `reload`）は拒否し、新しい設定は再起動で反映する。観測モードは、新規導入（DB 無し）か、止めた本番の DB の確認に使う。履歴のある DB では計画が本番と食い違いうる。計画の核は起動を確定せず前の担当も読まない。前の担当があるタスクは、前の作業ツリーを検査せずに（Git のポートが無いので）スティールとして計画する。未完了のゲート付きの起動の行があるとゲート付きのプールは計画しない。同じ DB で動く本番デーモンの進行は追わない。同じ設定で本番デーモンと並べて起動すると `metrics.port` の bind に失敗するので、別のポートの設定ファイルを使う。GitHub GraphQL のレート上限は、同じトークンか `gh` の認証を使うデーモンと共有する。
- `orca_run_changed` で止まった後の回復手順（REV47-001・Issue #73）：
  1. サービスを止める：`launchctl bootout gui/<uid>/jp.ideo-plus.worksteal`（launchd の `KeepAlive` の下では終了コード `3` の再起動が `ThrottleInterval 30` ごとに続くので、先に止める）。
  2. `worksteal acknowledge-orca-run --config <path> [--json]` を走らせる。本番の排他ロック（`<work_dir>/worksteal.lock`）を取れないとき（デーモンが稼働中）は DB に触れずに `3`。`orca run-current` で今の Run を引けないとき・DB が無いときも DB に触れずに `3`、設定の違反（`orca.caller_handle` の欠落を含む）は `2`。秘密の環境変数は読まない。
  3. 最後に適用した設定を使い、旧 Run の全タスクから配送の冪等印（`ws-idem:`）を照合する（未完了の起動および dispatch 不明の未処理停止の双方）。Orca の一覧に印が見つからない場合は「不在未確定（`Unconfirmed`）」として保留し、終了コード `3` で全件をロールバックする。外部確認により未起動であることを確認した対象のみ、1 件ずつ明示指定する `worksteal confirm-not-started --config <path> --key <idempotency-key> [--dry-run] [--json]` を実行して未起動確認済み（構造化ログ・SQLite 監査ログ記録・冪等、全件一括ワイルドカード不可、`--dry-run` は副作用 0）としたうえで `acknowledge-orca-run` を再実行する。印があり dispatch を特定できた場合は `worker-show --full` の `projection.liveness.verdict` が `exited` か確かめ、停止対象は `exited` なら完了、未終了なら dispatch と元の Run を保存して再開後の最優先停止へ引き継ぐ（1 件でも未特定なら全件ロールバック）。
     作業ツリーの照合で止まったら、設定したクローンの `git worktree list --porcelain` と対象ディレクトリの `git rev-parse --show-toplevel --path-format=absolute --git-common-dir` を照合する。旧世代の候補枝が 1 本であること、`git symbolic-ref HEAD` がその枝を返すこと、登録位置と作業ツリーの管理ディレクトリが互いに同じ実体を指すことを確認する。保存済みのパスでも登録と実体を再確認する。別枝・別の作業ツリーが同じ場所にある場合は、その内容を保全して元の枝と登録を戻し、受け入れを再実行する。
     全件を照合できたときだけ、Run の更新、配送行の処理、1 件ごとの監査を同じ SQLite トランザクションで確定する。終了確認済みなら `OrcaRunExited` として古い起動命令を打ち切る。既存の作業ツリーは引き継ぎ検査へ残す。起動済みでゲート記録が要る場合は dispatch を保存し、起動行を開いたままにする。再開後は `record_start` のみを再試行する。ゲート記録前に Run が再び変わっても、この受け入れ済みの配送は同じ記録だけを継続する。
     また、停止命令（`worker-stop`）が `stop_unknown`（終了未証明）を返した場合、システムは `worker-stop` を自動再送せず `worker-abandon` への自動代替も行わず、`worker-show` による終了確認監視と担当の Orca Bot への 1 回通知へ切り替える。
  4. 何度走らせても同じ状態に収まる。Run が一致していれば何も書かずに `0`（対象 0 件）。Run が一致したまま残る `failed_retry` は同じ Run の再試行なので移さない。
     標準出力を失った場合は、同じ DB の監査行から対象を読み戻せる。DB のパスが相対なら `daemon.work_dir` を基準にする。次の読み取り専用クエリの Run ID・タスク・世代を照合する。

     ```sql
     SELECT json_extract(summary, '$.orca_run_id') AS acknowledged_run,
            repo_id, task_key, epoch, json_extract(summary, '$.effect_type') AS effect_type,
            json_extract(summary, '$.from') AS previous_status, json_extract(summary, '$.attempts') AS attempts
       FROM audit_events
      WHERE event_type = 'OrcaRunAcknowledged'
      ORDER BY id DESC;
     ```
     `sqlite3 -readonly <DBの絶対パス>` で実行する。監査行は `storage.retention_days` の保存期間内に参照する。

  5. 成功を確認して `launchctl bootstrap gui/<uid> <plist>` で再開する。出力または監査行で対象の `repo`・`task_id`・`epoch` を確認する。タスクが `Assigned` の場合、`worksteal pause --config <path> --repo <repo>` で対象プールを止め、`worksteal report-status --config <path> --repo <repo> --task <task_id> --epoch <epoch> --request-action force-push` で保護された操作の要求を報告する。これは Git の操作を実行せず、リースを外して `Escalated` にする。`worksteal recover-task --config <path> --repo <repo> --task <task_id>` で `Queued` を確認し、`worksteal resume --config <path> --repo <repo>` で再開する。旧担当の終了を再起動時に観測してすでに `Cooldown` に入った場合は、期限まで待って `Queued` に戻す。次回割当は新しい epoch で起動を 1 回行い、dispatch と作業ツリーを保存する。既存作業ツリーの検査が通らない場合は差分を保全して原因を解決する。

### 3.2 再読込時（`worksteal reload` / `SIGHUP`）
- 稼働中の再読込は新設定ファイル全体を読み込み、起動時と完全に同一の検証パイプラインに通す（`REQ-WS-032`）。
- さらに再読込固有の不変条件検査として、以下を区分して評価する。
  - **ホット再読込可能フィールド**：`daemon.log_level`、`daemon.tick_interval_sec`、`global_limits.*`、`polling.*`、`repositories[]` の `heartbeat.*`、`retry.*`、`stale_pr_threshold_sec`、`issue_close_verify_grace_sec`、`worktree.*`、`priority.*`、`escalation.*`、`allowed_agents`、`allowed_models`、`forbidden_models`、`max_workers`（`new_max_workers >= current_busy_count` を満たす場合）、新規リポジトリ追加、および `Busy` ワーカーが存在しないリポジトリの削除。
  - **再読込拒否・デーモン再起動必須フィールド**（`CFG_RESTART_REQUIRED`）：`storage.sqlite_path`、`daemon.mode`、`daemon.work_dir`、`webhook.port`、`metrics.port` の変更。上のホット再読込可能フィールドに列挙されていないフィールド（`daemon.log_format`、`daemon.effects`、`storage.*` の残り、`webhook.*` の残り、`metrics.*` の残り、`orca.start_gate_command`、`orca.caller_handle`、既存リポジトリの `orca_repo_id`・`local_clone_path`・`lieutenant_bot`）の変更も、安全側で再起動必須として扱う。
  - **`Busy` 数との照合で拒否する変更**：`Busy` ワーカーが残存するリポジトリの削除（`CFG_REPO_REMOVAL_BUSY`）、および **`new_max_workers < current_busy_count` となる枠縮小**（`CFG_SHRINK_BELOW_BUSY`）。これらは不変条件 `Busy <= max_workers`（`REQ-WS-006`）および整合性を保護するため `reload` で必ず拒否する。
  - リポジトリは `repo`（`owner/repo`）で新旧を対応付ける。記述順の入れ替えだけでは差分にならない。
- 本番モードでは、新しい設定から外部コマンドのアダプタ（ラベル方針・連絡の経路・子作業ツリーの置き場・GitHub の期限・`heavy_queue`・追加したリポジトリの登録）を先に組み直す。§2.1・§2.7・§2.8 の本番の前提を満たさない、または組めない設定は、核へ渡す前に拒否する（`CFG_INCONSISTENT` などの違反として扱い、設定もアダプタも現行のまま）。Orca の呼び出し元ハンドルと Run は起動時のものを引き継ぐ（`run-current` は呼び直さない）。
- 検証に合格した場合のみ、単一イベントループのトランザクション境界で新設定へ原子的に差し替え、組み直したアダプタも同時に差し替える（その再読込の確定で出た配送も、差し替えた後のアダプタで行う）。組み直しでは GitHub の `rateLimit` の窓と冷却期限を引き継ぎ、起動前ゲートの表示名は前に引いたものを引き継ぐ（リポジトリを足したときだけ `orca repo list` を呼ぶ）。`reload` の応答は核の確定の直後に返し、続く配送を待たない（ただし組み直しの `orca repo list` は確定の前なので、リポジトリを足した再読込の応答はその 1 呼び出しを待つ）。制御ソケットの `reload` の応答は `{"config_hash": …, "changed": [ホット再読込で変わったフィールドのパス]}`（値は含めない）。
- 検証に失敗した場合は、新設定を破棄して現行の有効設定を完全に維持し、構造化エラーログ、`worksteal_config_reload_failures_total` メトリクス加算、および運用アラートを発行する。


### 3.3 エラーコード一覧

`worksteal-runtime` の `ConfigErrorCode` と 1 対 1 に対応する。起動時はすべて終了コード `2` で終了する。

| エラーコード | 段階 | 発生条件 |
| --- | --- | --- |
| `CFG_SYNTAX` | 事前走査 | YAML 構文エラー、UTF-8 でない入力、空文書（空白・コメントのみを含む）、複数文書、ルートが写像でない、写像キーがスカラーでない |
| `CFG_TOO_LARGE` | 事前走査 | 入力が 1 MiB（1,048,576 バイト）を超える、またはノード数が 10,000 を超える |
| `CFG_ALIAS_FORBIDDEN` | 事前走査 | アンカー（`&a`）またはエイリアス（`*a`）を 1 つでも含む（Billion Laughs を展開前に拒否する） |
| `CFG_TAG_FORBIDDEN` | 事前走査 | YAML タグ（`!!str`、`!foo` など）を含む |
| `CFG_DEPTH_EXCEEDED` | 事前走査 | 写像・配列のネスト深さが 32 を超える |
| `CFG_DUPLICATE_KEY` | 事前走査 | 同一写像内でキーが重複する（パーサの後勝ちによる黙殺を防ぐ。最初の出現で検証を続ける） |
| `CFG_UNKNOWN_FIELD` | 型付き検証 | スキーマにない未知キー（`deny_unknown_fields` 相当） |
| `CFG_MISSING_FIELD` | 型付き検証 | 必須フィールド、または条件付必須フィールド（`webhook.secret_env`、`polling.token_env`）の欠落 |
| `CFG_TYPE_MISMATCH` | 型付き検証 | 型不一致。引用付きスカラーは常に文字列、引用なしの `yes`・`on`・`1` は真偽値にならず、`"10"` は整数にならない。文字列欄（列挙欄を含む）・文字列配列要素に書いた引用なしの YAML 1.2 コアスキーマ数値（`-5`・`1e3`・`.inf`・`0x1F`・`0o17` など）・真偽値・null も型不一致とする。小数欄でコアスキーマの数値でない字句（`0.5e` など）も型不一致とする。メッセージには値そのものを含めない（`found a plain number` など） |
| `CFG_OUT_OF_RANGE` | 型付き検証 | 数値の範囲外（負数・ゼロを含む）。`schema_version` の `1` 以外、小数の `.nan`・`.inf`・負数も含む。`allowed_models`・`forbidden_models` の件数（64 超）と要素長（256 バイト超）も含む |
| `CFG_INVALID_ENUM` | 型付き検証 | 列挙外の文字列 |
| `CFG_INVALID_FORMAT` | 型付き検証 | 空文字・NUL 混入、`owner/repo` 形式違反、空白を含む `orca_repo_id`、環境変数名形式違反、`child_worktree_prefix` 形式違反、`metrics.path` 形式違反、正規化後に空になる `local_clone_path`、無効な IP アドレス、小数第 4 位以降の桁（末尾ゼロを含む）・指数表記・`0x`/`0o` 表記 |
| `CFG_FORBIDDEN_VALUE` | 型付き検証 | `storage.wal_mode: false`、`storage.sqlite_path: ":memory:"`、非ループバックの `webhook.bind_addr`。本番モードのデーモン起動時・再読込時の追加検査：非ループバックの `metrics.bind_addr`、相対パスの `daemon.work_dir`・`orca.start_gate_command`・`repositories[].local_clone_path` |
| `CFG_EMPTY_COLLECTION` | 型付き検証 | `repositories`・`allowed_agents`・`allowed_models`・`retry.backoff_secs` が空配列 |
| `CFG_INCONSISTENT` | 項目間検証 | `polling.timeout_sec >= interval_sec`、`backoff_max_sec < backoff_initial_sec`、`backoff_secs` の減少・長さ不足（`< max_attempts - 1`）、`webhook.enabled` と `polling.enabled` の同時無効化。本番モードのデーモン起動時・再読込時の追加検査：全リポジトリで `allowed_agents` の先頭要素が同じでない、再読込で本番のアダプタを組めない |
| `CFG_PORT_CONFLICT` | 項目間検証 | `webhook.port == metrics.port`（パスは `metrics.port`） |
| `CFG_DUPLICATE_REPO` | 項目間検証 | `repositories[].repo` の重複（パスは 2 件目以降） |
| `CFG_DUPLICATE_ORCA_REPO_ID` | 項目間検証 | `repositories[].orca_repo_id` の重複 |
| `CFG_DUPLICATE_CLONE_PATH` | 項目間検証 | 字句的に正規化（重複 `/`・`.`・`..`・末尾 `/` を畳み、絶対パスで根より上を指す `..` は捨てる。ファイルシステムは参照しない）した `local_clone_path` の重複 |
| `CFG_INVALID_GLOB` | 項目間検証 | `forbidden_models` の構文違反（閉じない `[`、空の `[]`・`[!]`、末尾の `\`、逆転した範囲、空パターン） |
| `CFG_FORBIDDEN_MODEL` | 項目間検証 | `allowed_models[j]` が `forbidden_models` のいずれかのパターンに大文字小文字無視で一致する（パスは `repositories[i].allowed_models[j]`） |
| `CFG_ENV_VAR_UNSET` | 項目間検証 | 必須の `secret_env`・`token_env` が参照する環境変数が未設定または空 |
| `CFG_RESTART_REQUIRED` | 再読込 | §3.2 の再起動必須フィールドの変更 |
| `CFG_REPO_REMOVAL_BUSY` | 再読込 | `Busy` ワーカーが残存するリポジトリの削除 |
| `CFG_SHRINK_BELOW_BUSY` | 再読込 | `new_max_workers < current_busy_count` となる枠縮小 |
| `CFG_SOCKET_PATH_TOO_LONG` | 型付き検証 | 正規化した `daemon.work_dir` に長い方の `/worksteal.dry-run.sock` を足したパスが 103 バイトを超える（macOS の `AF_UNIX` の `sun_path` 上限） |

事前走査の違反のうち `CFG_DUPLICATE_KEY` 以外は、最初の 1 件を検出した時点で走査を止めて単独で報告する（展開や後続の検証を行わない）。1 行に 256 段を超えるフロー形式の入れ子は、深さを数える前に YAML スキャナが拒否するため `CFG_SYNTAX` となる。

節の値が写像でない場合（`daemon: 5`、`repositories: [foo]`）は `CFG_TYPE_MISMATCH` だけを報告し、その配下の `CFG_MISSING_FIELD` は派生させない。値が null の節（`daemon:` だけの行）は省略と同じに扱うが、配列要素の null（`repositories: [~]`）は `CFG_TYPE_MISMATCH` とする。

`config_hash` は、既定値を適用した後の全フィールドを `(フィールドパス, 正規化値)` の列（スキーマ定義順、配列は記述順）にし、長さ接頭辞つきで連結した SHA-256 である。秘密情報は環境変数名だけが入る。IP アドレスは `IpAddr` の表示形式（`0:0:0:0:0:0:0:1` は `::1`）、`local_clone_path` は重複 `/`・`.`・末尾 `/` だけを畳んだパスで記録する（保持値は記述どおり）ので、これらの字句の違いはハッシュも再読込の差分も変えない。シンボリックリンクを越えると `..` の畳み込みは別の実体を指し得るので、`..` は畳まずに比べる。`..` が絡む差分は保守的に `CFG_RESTART_REQUIRED` となる。一意性検査（`CFG_DUPLICATE_CLONE_PATH`）だけは `..` も畳み、根より上を指す `..` は捨てる。キーの記述順やコメント、既定値の明示・省略の違いはハッシュを変えない。

---

### 3.4 CLI（`worksteal-cli`）の設定まわりのサブコマンドと終了コード

- 終了コード：`0` 成功、`1` ドメインの拒否（`StaleEpoch` など）、`2` 設定エラー、`3` 実行環境の異常（デーモン不在・期限切れ・`v` の不一致・`Busy`・`DryRun`・DB の異常）、`64` 使い方の誤り。`verify-epoch`・`report-complete`・`report-status` は `0`・`1` 以外をすべて拒否として扱い、pre-push 防護は非 0 で push を止める。
- 制御ソケットの場所は `--socket <path>` → 環境変数 `WORKSTEAL_SOCKET` → `--config <path>` の `daemon.work_dir` の順で決める（`--config` は `daemon.work_dir` と `daemon.effects` だけを読み、全体は検証しない。その段階のソケット（`worksteal.sock`・`worksteal.observe.sock`・`worksteal.dry-run.sock`）を引く。`status --config <path> --observe` か `--dry-run` は段階を上書きし、CLI の旗だけで段階を変えたデーモンに届ける。読めなければ `2`、どれも無ければ `64`）。pre-push 防護は `--socket` を埋め込む。
- `worksteal validate-config --config <path> [--json] [--production]`：§3.1 と同じ検証パイプラインを通し、全違反を `<コード> <パス>: <理由>`（`--json` は `{"valid":false,"violations":[…]}`）で出して `2`。`--production` は本番モードの前提（`orca.caller_handle` など）も確かめる。検証は 2 段階で、1 段目（基本の検証）の違反は全件出すが、1 段目に違反があると 2 段目（本番の前提）は評価しない（REV47-007）。`doctor` も同じ 2 段階である。DB・ソケット・外部コマンドには触れない。
- `worksteal doctor --config <path> [--json]`：設定の検証、外部コマンド（`gh`・`orca`・`git`・`lsof`・`sysctl`・`heavy-queue`・`plutil`）の絶対パス解決、`orca run-current`、`orca orchestration worker-start --help` の `--from <handle>`・`--worktree path:<path>`（実機確認 U-1・U-3）、`orca repo list` の `orca_repo_id`、`orca bot list` の `lieutenant_bot`（`orca-mail` なら `escalation.target_bot` も）、`lsof` 1 回の終了コードと所要時間（U-5、5 秒超は `warn`）、ソケットのパス長、`work_dir` の 0700、DB のスキーマ指紋（読み取り専用）、`orca_run_id` の照合（REV46-006）、macOS では `launchctl list jp.ideo-plus.worksteal` を点検する（設計 §4.1 の `launchctl print gui/<uid>/…` から逸脱した。uid を引く `unsafe` や依存を避けるためで、結果は `warn` にしか使わない）。結果は項目ごとの `ok`・`warn`・`fail` で、実行環境の `fail` があれば `3`、設定の違反だけなら `2`。外部コマンドの出力・パス・環境変数の値は書かない。
- `worksteal launchd-plist --config <path> --binary <abs path> --path <PATH>`：設計の雛形どおりの plist（`Label` `jp.ideo-plus.worksteal`、`KeepAlive.SuccessfulExit = false`、`ThrottleInterval 30`、`ExitTimeOut 330`、`Umask 63`、`PATH` と `LANG` だけの環境変数）を XML エスケープして標準出力へ書く。生成時に `daemon.work_dir` とその下の `logs` を 0700 で準備する。生成コマンドの成功を確認してから plist を `launchctl bootstrap` に渡す。`--path` は必須で、欠落・空は `64`（既定の系統のパスでは `orca`・`gh` を解決できず本番のデーモンが起動しないため。REV47-012）。`--config`・`--binary`・`--path` が制御文字（改行・NUL・U+0001〜U+001F など）を含めば `64`、`daemon.work_dir` が含めば `2`（XML 1.0 として不正な plist を書かない。REV47-003）。`webhook.secret_env`・`polling.token_env` の値も `HOME` も書かない（秘密の渡し方は未決 N10）。
- `worksteal acknowledge-orca-run --config <path> [--json]`：`orca_run_changed` で止まった後のオフラインの回復（§3.1 の手順、REV47-001）。成功は `0`（対象 0 件も `0`）、設定の違反は `2`、デーモンが稼働中・`orca run-current` の失敗・DB の異常は `3`、未知・重複のオプション・余った位置引数・`--config` の欠落は `64`。
- `worksteal events --config <path> [--since <id>] [--limit <n>] [--json]`：デーモンなしで `audit_events` を読み取り専用で読む（読み取り専用の開き方とスキーマ指紋の検査は `status --offline` と同じで、デーモンの稼働中にも打てる）。`--since` が無ければ末尾の `--limit` 行（既定 `100`、上限 `10000`）を `id` の昇順で、`--since <id>` があればその `id` より後の行を `--limit` 行まで出す。文面は 1 行 1 件（`id commit_seq occurred_at event_type repo task epoch summary`、値の無い欄は `-`）、`--json` は 1 行 1 件の JSON。DB がまだ無ければ標準エラーにその旨を書き、何も出さずに `0` で終わる（DB は作らない）。設定の違反は `2`、DB を読めない・スキーマが違うときは `3`、使い方の誤りは `64`。
- サブコマンドは 20 個（`daemon`・ソケット経由の 13 個〔`enqueue`・`exclude`・`unexclude`・`reprioritize`・`complete-task`・`recover-task`・`pause`・`resume`・`reload`・`status`・`verify-epoch`・`report-complete`・`report-status`〕・`validate-config`・`doctor`・`launchd-plist`・`acknowledge-orca-run`・`confirm-not-started`・`events`）。
- 制御ソケットに届かないときのエラー文は `worksteal: daemon unreachable` で、ソケットのパスは出さない（設計 §4.3 の `(socket=<path>)` からの意図した逸脱。利用者のホームディレクトリ〔`/Users/…`〕を出力に出さないことを優先した。REV47-014）。
- 既存 DB を開くときは、まず読み取り専用接続で残存 WAL を含めて識別情報とスキーマ指紋を調べる。書き込み接続でも同じ検査を行い、検査中は接続終了時のチェックポイントを抑止する。これにより、事前検査の後でファイルが差し替わった場合も、不一致の DB 本体とコミット済み WAL を保全して起動を拒否する。
- 本体が空または欠落し、非空の `-wal` が残る組は、読取経路と通常起動の双方が終了コード 3 で拒否する。本体がない場合は新規作成前に WAL の有無と長さを確認する。設定名がシンボリックリンクなら、各相対リンクをその親ディレクトリからたどり、リンク先の実体名に対応する WAL も検査する。循環などでリンクを解決できない場合は検査失敗として扱う。接続は既存ファイルを開くフラグを用い、最初のページを読む前に SQLite が開いた名前で組を検査する。非空 WAL のない空ファイルは初期化できる。
- 保全の対象は、停止中の組と、事前検査から実際の接続までの差し替えである。接続後に外部プロセスがファイルを切り詰めたり、一方だけを入れ替え続けたりすると、ファイル検査からページ読み込みまでの整合性は保証できない。本体も WAL もない場所へ、WAL だけを別プロセスが新規本体の作成と同時に置いた場合も、2 ファイルの操作は原子的ではない。復旧中はサービスの自動起動とほかの書き手を止めておく。
- スキーマ不一致で起動できない場合は次の順で復旧する。
  1. サービスを停止し、自動再起動を止め、DB を開いているプロセスがないことを確認する。
  2. 本体が空または欠落していたら、その状態と残存 WAL を退避し（シンボリックリンク指定ではリンクの参照先と実体名の `-wal` を確認する）、対応する世代の本体を含む整合したバックアップを探す。空の本体の作成・WAL の削除・別世代との組み合わせを行わない。停止した状態で最新の DB 本体と、存在する同名の `-wal` を同じ時点の一組として退避し、両方のバイト列が原本と一致することを確認する。以後の確認は別ディレクトリの複製で行う。
  3. このスキーマと未処理ペイロードの両方を読める版を用意する。複製を指す設定で `worksteal doctor --config <path>` の database 項目と `worksteal status --offline --config <path>` による行の復元を確認する。複製を読み取り専用で開き、`outbox_entries` の未処理の停止指示・通知の冪等キー、状態、ペイロードと、`worker_dispatches` の各世代の担当、dispatch、作業ツリーを照合する。
  4. 照合できた版と最新の整合した組でサービスを再開する。照合できるまでは停止と退避原本を維持する。
- 読み取り専用の経路（`status --offline`・`doctor`・`events`・`daemon --dry-run`・`daemon --observe`）は DB を `SQLITE_OPEN_READ_ONLY` で開き、DB 本体のバイト列と表の行は一切変えない。ただし WAL モードの DB を、デーモンを止めた後（`-wal`・`-shm` が消えた状態）に開くと、SQLite は読み取りのために空の `-wal` と共有メモリの索引 `-shm` を作り、閉じた後も残しうる（REV47-002）。稼働中のデーモンと競合して壊しうる `immutable=1` は使わない。SC-026 は DB 本体のバイト列が変わらないこと・`-wal` にフレームが無いことを確かめる。DB がまだ無いとき、`status --offline` は空の初期状態の要約に `"database": "absent"`（文面では `database: absent (not created yet)`）を添えて `0` で終わり、何も作らない。`status --offline` と `--dry-run` も `doctor` と同じくスキーマ指紋を検証し、ずれた DB は `3` で拒否する（REV47-013）。

## 4. PBT 必須テストクラス一覧

`worksteal-runtime` の設定パーサは、以下の全テストクラスに対する PBT を CI 必須ゲートとする（`REQ-WS-029`, `REQ-WS-031`, `REQ-WS-032`）。

| テストクラス | テスト入力パターン | 期待する不変条件 |
| --- | --- | --- |
| 構文破損 YAML | 未閉鎖クォート、不正インデント、バイナリゴミ、空ファイル、巨大ファイル（>1 MiB） | パニックせず必ず `Err` を返す。構文破損は `CFG_SYNTAX`、巨大ファイルはパース前に `CFG_TOO_LARGE`（ファイルを有界に読み込むこと自体は 3c のローダの責務） |
| アンカー爆弾（Billion Laughs） | 再帰・指数展開 YAML エイリアス／アンカー | メモリ枯渇・ハングせず、最初のアンカーで `CFG_ALIAS_FORBIDDEN`、深さ・ノード数上限で `CFG_DEPTH_EXCEEDED`・`CFG_TOO_LARGE` として即座に拒否する |
| 未知キー混入 | ルート・各セクション・`repositories[]` 内のランダム未知キー | `deny_unknown_fields` により必ず `CFG_UNKNOWN_FIELD` で拒否する |
| 型不一致 | 整数欄に文字列／真偽値／配列、真偽値欄に `"yes"`/`1` 等 | 暗黙変換を行わず型エラーで拒否する |
| 負数・ゼロ・範囲外 | `max_workers=0`, `inactivity_timeout_sec=-1`, `max_kern_num_files_ratio=0.0 / 1.2 / NaN / Inf` | 範囲制約違反として拒否する |
| 上限逆転 | `polling.timeout_sec >= polling.interval_sec`、`backoff_max_sec < backoff_initial_sec`、非単調 `backoff_secs` | 論理整合エラーで拒否する |
| 禁止モデル交差 | 任意の `forbidden_models` パターン（例：`["*high*", "*xhigh*"]` 等）と交差するモデル名を `allowed_models` へ投入（大文字小文字混在含む） | 必ず `CFG_FORBIDDEN_MODEL` で拒否する（`forbidden_models: []` 時は拒否しない） |
| バインドアドレス不正 | `webhook.bind_addr: "0.0.0.0"`（非ループバック）、`metrics.bind_addr: "not-an-ip"`（無効 IP） | `webhook.bind_addr` はループバック違反、`metrics.bind_addr` は無効 IP として拒否する（`metrics.bind_addr` の有効 LAN IP や `"0.0.0.0"` は許可） |
| 重複リポジトリ・重複パス・ポート衝突 | 同一 `owner/repo`・同一 `orca_repo_id`・同一 `local_clone_path` の重複登録、`webhook.port == metrics.port` | 一意性違反で拒否する |
| 空配列・空バックオフ・バックオフ長不足 | `repositories: []`, `allowed_models: []`, `retry.backoff_secs: []`, `backoff_secs.len() < max_attempts - 1` | 空集合・長さ不足違反で拒否する |
| 再読込原子性・枠縮小拒否 | 有効設定稼働中にランダム不正 YAML、再起動必須項目変更、または `new_max_workers < current_busy_count` で `reload` 実行 | 現行設定のハッシュおよび全パラメータが 1 ビットも変化しない |

---

## 5. `worksteal.yaml` 具体例

### 5.1 完全設定例（`fraktor-rs` と `worksteal` の 2 リポジトリ同時管理）

以下は 1 デーモンで `j5ik2o/fraktor-rs` と `ideo-plus/worksteal` を同時管理する実践設定例である。パスと UUID は環境ごとの値へ置き換えて使用し、秘密情報は環境変数経由で注入する。

```yaml
schema_version: 1

daemon:
  mode: launchd
  work_dir: /var/lib/worksteal
  log_level: info
  log_format: json
  effects: production
  tick_interval_sec: 10

global_limits:
  max_kern_num_files_ratio: 0.50
  max_concurrent_lean_builds: 1
  max_concurrent_apalache_runs: 1
  heavy_queue:
    enabled: true
    binary_path: heavy-queue
    status_timeout_sec: 5

storage:
  sqlite_path: /var/lib/worksteal/state.sqlite3
  wal_mode: true
  busy_timeout_ms: 5000
  retention_days: 30
  webhook_dedup_ttl_sec: 86400
  snapshot_interval_sec: 300

webhook:
  enabled: true
  bind_addr: 127.0.0.1
  port: 18765
  secret_env: WORKSTEAL_WEBHOOK_SECRET
  max_body_bytes: 1048576
  orca_forward_source: orca-github-events

polling:
  enabled: true
  interval_sec: 60
  timeout_sec: 30
  backoff_initial_sec: 15
  backoff_max_sec: 600
  auth_source: gh_cli

metrics:
  enabled: true
  bind_addr: 127.0.0.1
  port: 19108
  path: /metrics

repositories:
  - repo: ideo-plus/worksteal
    orca_repo_id: 00000000-0000-4000-8000-000000000001
    local_clone_path: /srv/repos/ideo-plus/worksteal
    lieutenant_bot: worksteal-lieutenant
    max_workers: 2
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
      - gemini-4-neon-low
    forbidden_models:
      - "*high*"
      - "*xhigh*"
    heartbeat:
      inactivity_timeout_sec: 900
      grace_period_sec: 120
      fast_fail_on_quota_429: true
      fast_fail_on_process_exit: true
      extend_on_worktree_process: true
      extend_on_heavy_queue: true
    retry:
      max_attempts: 3
      backoff_secs: [30, 120, 300]
    stale_pr_threshold_sec: 3600
    issue_close_verify_grace_sec: 120
    worktree:
      unpushed_diff_policy: handover_or_escalate
      child_worktree_prefix: ws-steal
    priority:
      bug_first_labels:
        - bug
        - bug-first
        - regression
      severity_labels:
        - severity:critical
        - severity:high
      exclude_labels:
        - worksteal:exclude
        - blocked:human
    escalation:
      target_bot: worksteal-lieutenant
      channel: orca-mail
      include_diff_summary: true

  - repo: j5ik2o/fraktor-rs
    orca_repo_id: 00000000-0000-4000-8000-000000000002
    local_clone_path: /srv/repos/j5ik2o/fraktor-rs
    lieutenant_bot: fraktor-lieutenant
    max_workers: 3
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
      - gemini-4-neon-low
    forbidden_models:
      - "*high*"
      - "*xhigh*"
    heartbeat:
      inactivity_timeout_sec: 900
      grace_period_sec: 120
      fast_fail_on_quota_429: true
      fast_fail_on_process_exit: true
      extend_on_worktree_process: true
      extend_on_heavy_queue: true
    retry:
      max_attempts: 3
      backoff_secs: [30, 120, 300]
    stale_pr_threshold_sec: 3600
    issue_close_verify_grace_sec: 120
    worktree:
      unpushed_diff_policy: handover_or_escalate
      child_worktree_prefix: frk-steal
    priority:
      bug_first_labels:
        - bug
        - bug-first
        - regression
      severity_labels:
        - severity:critical
        - severity:high
      exclude_labels:
        - worksteal:exclude
        - blocked:human
    escalation:
      target_bot: fraktor-lieutenant
      channel: orca-mail
      include_diff_summary: true
```

### 5.2 単一リポジトリ最小構成例

既定値を最大限に活用した最小構成例を以下に示す。

```yaml
schema_version: 1

daemon:
  work_dir: /var/lib/worksteal

storage:
  sqlite_path: /var/lib/worksteal/state.sqlite3

webhook:
  secret_env: WORKSTEAL_WEBHOOK_SECRET

repositories:
  - repo: ideo-plus/worksteal
    orca_repo_id: 00000000-0000-4000-8000-000000000001
    local_clone_path: /srv/repos/ideo-plus/worksteal
    lieutenant_bot: worksteal-lieutenant
    max_workers: 2
    allowed_agents:
      - antigravity
    allowed_models:
      - gemini-4-neon-medium
```
