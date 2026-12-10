# YAML 設定ファイルスキーマ仕様：`worksteal.yaml`

- 対象ファイル名：`worksteal.yaml`
- 現行スキーマバージョン：`schema_version: 1`
- 対象リポジトリ：`https://github.com/ideo-plus/worksteal`
- 関連 Issue：`https://github.com/ideo-plus/worksteal/issues/2`（親 Issue：`https://github.com/ideo-plus/worksteal/issues/1`）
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
| `daemon.work_dir` | string | 必須 | なし | 非空のディレクトリパス | 空文字、NUL 文字混入 | `REQ-WS-001` |
| `daemon.log_level` | string | 任意 | `"info"` | `"error"` \| `"warn"` \| `"info"` \| `"debug"` \| `"trace"` | 列挙外文字列 | `REQ-WS-030` |
| `daemon.log_format` | string | 任意 | `"json"` | `"json"` \| `"pretty"` | 列挙外文字列 | `REQ-WS-030` |
| `daemon.dry_run` | boolean | 任意 | `false` | `true` \| `false`（CLI `--dry-run` が優先上書き） | 非真偽値 | `REQ-WS-002` |
| `daemon.pause_state_file` | string | 任意 | `"<work_dir>/pause.state"` | 非空パス | 空文字、NUL 文字混入 | `REQ-WS-003` |
| `daemon.tick_interval_sec` | integer | 任意 | `10` | `1..=300` | `0` 以下、`301` 以上、非整数 | `REQ-WS-001` |

### 2.2 `global_limits`（グローバルホスト資源上限）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `global_limits.max_kern_num_files_ratio` | number | 任意 | `0.50` | `0.05 <= x <= 0.80`（境界で `Permille` `50..=800` へ変換） | `NaN`、`Inf`、`<= 0.0`、`> 0.80`、非数値 | `REQ-WS-007` |
| `global_limits.max_concurrent_lean_builds` | integer | 任意 | `1` | `1..=16` | `0` 以下、`17` 以上 | `REQ-WS-007` |
| `global_limits.max_concurrent_apalache_runs` | integer | 任意 | `1` | `1..=16` | `0` 以下、`17` 以上 | `REQ-WS-007` |
| `global_limits.heavy_queue.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-007`, `REQ-WS-015` |
| `global_limits.heavy_queue.binary_path` | string | 任意 | `"heavy-queue"` | `enabled=true` のとき非空 | `enabled=true` で空文字 | `REQ-WS-015` |
| `global_limits.heavy_queue.status_timeout_sec` | integer | 任意 | `5` | `1..=60` | `0` 以下、`61` 以上 | `REQ-WS-015` |

### 2.3 `storage`（永続ストア）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `storage.sqlite_path` | string | 必須 | なし | 非空パス（親ディレクトリ作成可能） | 空文字、`:memory:` の本番指定 | `REQ-WS-033` |
| `storage.wal_mode` | boolean | 任意 | `true` | `true` のみ推奨（`false` は起動拒否または警告） | `false`（クラッシュ耐性要件違反） | `REQ-WS-033` |
| `storage.busy_timeout_ms` | integer | 任意 | `5000` | `100..=60000` | `99` 以下、`60001` 以上 | `REQ-WS-033` |
| `storage.retention_days` | integer | 任意 | `30` | `1..=365` | `0` 以下、`366` 以上 | `REQ-WS-033` |
| `storage.snapshot_interval_sec` | integer | 任意 | `300` | `30..=86400` | `29` 以下、`86401` 以上 | `REQ-WS-033` |

### 2.4 `webhook`（ローカル Webhook 受信口）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `webhook.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-010` |
| `webhook.bind_addr` | string | 任意 | `"127.0.0.1"` | ループバック IP（`127.0.0.1` または `::1`）のみ許可 | `0.0.0.0` や非ループバック IP（既定拒否） | `REQ-WS-010` |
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

### 2.6 `metrics`（Prometheus メトリクス）

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `metrics.enabled` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-030` |
| `metrics.bind_addr` | string | 任意 | `"127.0.0.1"` | ループバック IP（`127.0.0.1` または `::1`）のみ許可 | 非ループバック IP | `REQ-WS-030` |
| `metrics.port` | integer | 任意 | `19108` | `1024..=65535`（`webhook.port` と重複不可） | 範囲外、ポート衝突 | `REQ-WS-030` |
| `metrics.path` | string | 任意 | `"/metrics"` | `/` で始まる非空 ASCII パス | `/` 以外で開始、空白混入 | `REQ-WS-030` |

公開メトリクス名体系（`worksteal_` プレフィックス統一）：
- `worksteal_active_workers{repo}`（Gauge）
- `worksteal_queue_depth{repo,tier}`（Gauge）
- `worksteal_steals_total{repo,reason}`（Counter）
- `worksteal_stale_epoch_rejections_total{repo}`（Counter）
- `worksteal_escalations_total{repo,reason}`（Counter）
- `worksteal_config_reload_failures_total`（Counter）
- `worksteal_host_kern_num_files_permille`（Gauge）

### 2.7 `repositories[]`（リポジトリ別プール定義）

`repositories` は 1 件以上の要素を持つ配列とする（空配列は拒否）。`repo`（`owner/repo`）の重複を禁止する。

| フィールドパス | 型 | 必須 | 既定値 | 制約条件 | 拒否条件 | 対応要求 |
| --- | --- | --- | --- | --- | --- | --- |
| `repositories[].repo` | string | 必須 | なし | `owner/repo` 形式、配列内一意 | 形式違反、重複リポジトリ | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].orca_repo_id` | string | 必須 | なし | 非空の Orca Repo UUID | 空文字、空白混入 | `REQ-WS-005` |
| `repositories[].local_clone_path` | string | 必須 | なし | 非空のローカル主クローンパス | 空文字、NUL 文字混入 | `REQ-WS-005` |
| `repositories[].lieutenant_bot` | string | 必須 | なし | 非空の担当中将識別子 | 空文字 | `REQ-WS-026` |
| `repositories[].max_workers` | integer | 必須 | なし | `1..=64`（`MaxWorkers`） | `0` 以下、`65` 以上、非整数 | `REQ-WS-006`, `REQ-WS-031` |
| `repositories[].allowed_agents` | string[] | 必須 | なし | 1 件以上の非空文字列配列（例：`["antigravity"]`） | 空配列、空要素 | `REQ-WS-005` |
| `repositories[].allowed_models` | string[] | 必須 | なし | 1 件以上、すべて `forbidden_models` に抵触しないこと | 空配列、禁止モデル混入 | `REQ-WS-005`, `REQ-WS-031` |
| `repositories[].forbidden_models` | string[] | 任意 | `["*high*", "*xhigh*"]` | グロブ／トークン拒否リスト（既定パターン削除不可） | 既定の `high`/`xhigh` 保護を無効化する空指定 | `REQ-WS-031` |
| `repositories[].heartbeat.inactivity_timeout_sec` | integer | 任意 | `900` | `60..=7200`（既定 15 分） | `59` 以下、`7201` 以上 | `REQ-WS-017` |
| `repositories[].heartbeat.grace_period_sec` | integer | 任意 | `120` | `0..=1800`（既定 2 分） | 負数、`1801` 以上 | `REQ-WS-017` |
| `repositories[].heartbeat.fast_fail_on_quota_429` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-016` |
| `repositories[].heartbeat.fast_fail_on_process_exit` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-016` |
| `repositories[].heartbeat.extend_on_worktree_process` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-015` |
| `repositories[].heartbeat.extend_on_heavy_queue` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-015` |
| `repositories[].retry.max_attempts` | integer | 任意 | `3` | `1..=10`（`RetryLimit`） | `0` 以下、`11` 以上 | `REQ-WS-024` |
| `repositories[].retry.backoff_secs` | integer[] | 任意 | `[30, 120, 300]` | 要素数 `>= 1`、各要素 `1..=86400`、非減少列 | 空配列、`0` 以下、減少列 | `REQ-WS-024` |
| `repositories[].stale_pr_threshold_sec` | integer | 任意 | `3600` | `300..=86400`（既定 1 時間） | `299` 以下、`86401` 以上 | `REQ-WS-011` |
| `repositories[].worktree.unpushed_diff_policy` | string | 任意 | `"handover_or_escalate"` | `"handover_or_escalate"` \| `"escalate_only"` | 列挙外文字列 | `REQ-WS-023` |
| `repositories[].worktree.child_worktree_prefix` | string | 任意 | `"ws-steal"` | `[a-z0-9_-]{1,32}` | パストラバーサル（`..`, `/`）、空文字 | `REQ-WS-021` |
| `repositories[].priority.bug_first_labels` | string[] | 任意 | `["bug", "bug-first", "regression"]` | 非空文字列の配列 | 空要素混入 | `REQ-WS-011` |
| `repositories[].priority.severity_labels` | string[] | 任意 | `["severity:critical", "severity:high"]` | 非空文字列の配列 | 空要素混入 | `REQ-WS-011` |
| `repositories[].priority.exclude_labels` | string[] | 任意 | `["worksteal:exclude", "blocked:human"]` | 非空文字列の配列 | 空要素混入 | `REQ-WS-009` |
| `repositories[].escalation.target_bot` | string | 任意 | `lieutenant_bot` と同値 | 非空の通知先ボット識別子 | 空文字 | `REQ-WS-024`, `REQ-WS-026` |
| `repositories[].escalation.channel` | string | 任意 | `"orca-mail"` | `"orca-mail"` \| `"stdout"` | 列挙外文字列 | `REQ-WS-026` |
| `repositories[].escalation.include_diff_summary` | boolean | 任意 | `true` | `true` \| `false` | 非真偽値 | `REQ-WS-023`, `REQ-WS-026` |

---

## 3. 起動時および再読込時のエラー仕様

### 3.1 起動時（Fail-First）
- `worksteal` は起動処理の最前段（SQLite オープン、Webhook ポートバインド、および Orca ワーカー操作のすべてより前）で `worksteal.yaml` をパース・検証する（`REQ-WS-031`）。
- 1 件でも違反がある場合、以下の構造化エラーを標準エラーへ出力し、終了コード `2`（設定エラー）で即座に終了する。
  - エラーコード（例：`CFG_UNKNOWN_FIELD`、`CFG_FORBIDDEN_MODEL`、`CFG_OUT_OF_RANGE`、`CFG_DUPLICATE_REPO`）
  - 違反フィールドパス（例：`repositories[0].allowed_models[1]`）
  - 違反理由と期待される制約
- 複数違反がある場合は可能な限り全違反を一覧出力し、運用者が 1 回で修正できるようにする。

### 3.2 再読込時（`worksteal reload` / `SIGHUP`）
- 稼働中の再読込は新設定ファイル全体を読み込み、起動時と完全に同一の検証パイプラインに通す（`REQ-WS-032`）。
- 検証に合格した場合のみ、単一イベントループのトランザクション境界で新設定へ原子的に差し替える（既に稼働中のワーカーは強制終了せず、次回割当・ハートビート評価から新設定を適用する）。
- 検証に失敗した場合は、新設定を破棄して現行の有効設定を完全に維持し、構造化エラーログ、`worksteal_config_reload_failures_total` メトリクス加算、および運用アラートを発行する。

---

## 4. PBT 必須テストクラス一覧

`worksteal-runtime` の設定パーサは、以下の全テストクラスに対する PBT を CI 必須ゲートとする（`REQ-WS-029`, `REQ-WS-031`, `REQ-WS-032`）。

| テストクラス | テスト入力パターン | 期待する不変条件 |
| --- | --- | --- |
| 構文破損 YAML | 未閉鎖クォート、不正インデント、バイナリゴミ、空ファイル、巨大ファイル（>1 MiB） | パニックせず必ず `Err(ConfigError::Syntax)` を返す |
| アンカー爆弾（Billion Laughs） | 再帰・指数展開 YAML エイリアス／アンカー | メモリ枯渇・ハングせずノード数／深度上限で即座に拒否する |
| 未知キー混入 | ルート・各セクション・`repositories[]` 内のランダム未知キー | `deny_unknown_fields` により必ず `Err(ConfigError::UnknownField)` で拒否する |
| 型不一致 | 整数欄に文字列／真偽値／配列、真偽値欄に `"yes"`/`1` 等 | 暗黙変換を行わず型エラーで拒否する |
| 負数・ゼロ・範囲外 | `max_workers=0`, `inactivity_timeout_sec=-1`, `max_kern_num_files_ratio=0.0 / 1.2 / NaN / Inf` | 範囲制約違反として拒否する |
| 上限逆転 | `polling.timeout_sec >= polling.interval_sec`、`backoff_max_sec < backoff_initial_sec`、非単調 `backoff_secs` | 論理整合エラーで拒否する |
| 禁止モデル混入 | `allowed_models` へ `*high*` / `*xhigh*`（大文字小文字混在含む）を投入 | 必ず `Err(ConfigError::ForbiddenModel)` で拒否する |
| 非ループバック指定 | `webhook.bind_addr: "0.0.0.0"`、`metrics.bind_addr: "192.168.1.10"` | 既定でループバック違反として拒否する |
| 重複リポジトリ・ポート衝突 | 同一 `owner/repo` の重複登録、`webhook.port == metrics.port` | 一意性違反で拒否する |
| 空配列・空バックオフ | `repositories: []`, `allowed_models: []`, `retry.backoff_secs: []` | 空集合違反で拒否する |
| 再読込原子性 | 有効設定稼働中にランダム不正 YAML で `reload` 実行 | 現行設定のハッシュおよび全パラメータが 1 ビットも変化しない |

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
  dry_run: false
  pause_state_file: /var/lib/worksteal/pause.state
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
