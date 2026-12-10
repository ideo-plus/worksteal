# ドメインモデルおよびクレート境界設計：`worksteal`

- 対象リポジトリ：`https://github.com/ideo-plus/worksteal`
- 関連 Issue：`https://github.com/ideo-plus/worksteal/issues/2`（親 Issue：`https://github.com/ideo-plus/worksteal/issues/1`）
- 上流要求正本：[docs/spec/srs.md](../spec/srs.md)
- 設定スキーマ仕様：[docs/design/config-schema.md](config-schema.md)

---

## 1. クレート構成と依存方向

本システムは Functional Core（純粋ドメイン層）と Imperative Shell（副作用・実行・検証ツール層）を物理クレート境界で分離する。依存関係は常に Shell から Core への単方向のみを許可し、Core が外部クレートや OS 資源へ依存することを構造的に禁止する。

```mermaid
flowchart TB
    CLI["worksteal-cli\n(CLI / launchd エントリポイント / --dry-run 出力)"]
    RT["worksteal-runtime\n(Imperative Shell: 単一イベントループ / アダプタ / SQLite WAL / 設定ローダ)"]
    DOM["worksteal-domain\n(Functional Core: 純粋 Rust / Aeneas・Lean 4 抽出対象)"]
    LINT["worksteal-lint\n(syn AST リンタ / CI 静的ゲート)"]

    CLI --> RT
    CLI --> DOM
    RT --> DOM
    LINT -. "AST 検査 (依存なし)" .-> DOM
    LINT -. "AST 検査 (依存なし)" .-> RT
    LINT -. "AST 検査 (依存なし)" .-> CLI
```

| クレート | 役割 | 依存許可 | 検証手段 |
| --- | --- | --- | --- |
| `worksteal-domain` | Domain Primitive、集約、状態機械、スケジューリング・スティーリング・ハートビート・フェンシング・権限境界の純粋判定器 | `core` / `alloc`（標準ライブラリ非 I/O サブセットのみ） | Charon / Aeneas → Lean 4（5 定理、`sorry 0`）、単体テスト、`worksteal-lint` |
| `worksteal-runtime` | 単一イベントループ、`worksteal.yaml` ローダ・境界検証、SQLite WAL 永続化、外部アダプタ群（GitHub / Webhook / Orca / Git / Host / Prometheus） | `worksteal-domain`、非同期ランタイム、SQLite、HTTP/YAML パーサ | Quint ITF 1:1 MBT、PBT（YAML / Webhook / GraphQL JSON）、`worksteal-lint` |
| `worksteal-cli` | `launchd` デーモン起動、管理サブコマンド（`enqueue` / `exclude` / `reprioritize` / `pause` / `resume` / `reload` / `status`）、`--dry-run` 出力 | `worksteal-runtime`、`worksteal-domain`、CLI 引数パーサ | 結合テスト、MBT、`worksteal-lint` |
| `worksteal-lint` | `syn` クレートを用いた独自 AST リンタ。Functional Core 制約およびリポジトリ設計規約を CI で機械強制する | `syn`、`walkdir` 等の解析用クレートのみ | リンタ自身の正負テスト（違反コードを確実に検出） |

---

## 2. Functional Core（`worksteal-domain`）設計

### 2.1 Charon / Aeneas 適合制約

`worksteal-domain` は Charon で LLBC へ抽出し、Aeneas で Lean 4 の純粋関数へ自動翻訳する対象である（`REQ-WS-027`）。したがって以下の制約をクレート全体で厳守し、`worksteal-lint` で機械強制する。

1. **I/O および環境依存の完全禁止**：`std::io`、`std::fs`、`std::net`、`std::process`、`std::env`、`std::time::SystemTime` / `Instant` の使用を禁止する。時刻はすべて呼び出し元から `TimestampSecs` 値として渡す。
2. **ロック・同期プリミティブおよび内部可変性の完全禁止**：`Cell`、`RefCell`、`UnsafeCell`、`Mutex`、`RwLock`、`Atomic*`、`Rc`、`Arc` を禁止する。状態更新は通常の排他可変参照 `&mut self` で記述し、Aeneas の借用翻訳に委ねる。
3. **`unsafe` の完全禁止**：クレート先頭に `#![forbid(unsafe_code)]` を置き、FFI や生ポインタを一切使わない。
4. **浮動小数点の完全禁止**：`f32` / `f64` を禁止する。`kern.num_files` 使用率などの比率は千分率 `Permille`（`u16`, `0..=1000`）で表現する。
5. **静的ディスパッチと具体型**：`dyn Trait`、高階クロージャ（`Fn` / `FnMut` / `FnOnce` を受け取る汎用高階 API）、複雑なジェネリクスを避け、具体的な `struct` と `enum` および単一ループ・有界サイズコレクションで構成する。
6. **チェック付き整数算術**：`FencingEpoch` 加算、バックオフ時刻計算、スロット計数はすべて `checked_add` / `checked_sub` / `saturating_*` を用い、算術オーバーフローによるパニックや巻き戻しを不可能にする。
7. **純粋データによる入出力（Command / Event / Effect）**：外部からの入力は `DomainCommand`、状態変化の事実は `DomainEvent`、実行すべき副作用の要求は `DomainEffect` として純粋データで返す。

### 2.2 Domain Primitive（値オブジェクト）一覧

すべてのプリミティブは生成関数（`try_new`）で不変条件を検証し、不正値の生成を型システムで不可能にする。

| 型名 | 内部表現 | 不変条件・生成時検証 | 対応要求 |
| --- | --- | --- | --- |
| `RepoId` | `String`（非空） | `owner/repo` 形式（`/` が 1 つ、前後非空、空白・制御文字なし） | `REQ-WS-005` |
| `TaskId` | `enum { GitHubIssue(u64), GitHubPr(u64), LocalTask(u64) }` | 各番号は `>= 1` | `REQ-WS-008`, `REQ-WS-009` |
| `WorkerId` | `String`（非空） | 1〜128 文字の ASCII 識別子 | `REQ-WS-005` |
| `FencingEpoch` | `u64` | `>= 1`。`checked_next()` で単調増加し、`u64::MAX` 到達時はエラー | `REQ-WS-018`, `REQ-WS-019` |
| `MaxWorkers` | `u16` | `1..=64` の有界正整数 | `REQ-WS-006` |
| `DurationSecs` | `u64` | 非負秒数（タイムアウト用は `>= 1` を別スマートコンストラクタで強制） | `REQ-WS-017`, `REQ-WS-024` |
| `TimestampSecs` | `u64` | UNIX エポック秒の純粋値。比較・差分はチェック付き算術 | `REQ-WS-015`, `REQ-WS-017` |
| `Permille` | `u16` | `0..=1000`（`500` = 50.0%） | `REQ-WS-007` |
| `RetryLimit` | `u8` | `1..=10`（既定 `3`） | `REQ-WS-024` |
| `AttemptCount` | `u8` | `0..=u8::MAX`。`checked_inc()` で加算 | `REQ-WS-024` |
| `ModelName` | `String`（非空） | 小文字化判定で `high` / `xhigh` トークンを含む禁止モデルを既定拒否 | `REQ-WS-031` |
| `PriorityTier` | `enum { MergeQueueRecovery = 0, StalePrRecovery = 1, BugFirst = 2, Normal = 3 }` | 数値が小さいほど高優先（厳格全順序） | `REQ-WS-011` |
| `RestrictedAction` | `enum { ForcePush, BranchProtectionChange, DesignApproval, CiWorkflowChangeApproval, ExternalRepoOperation }` | 禁止操作 5 領域の網羅列挙 | `REQ-WS-004`, `REQ-WS-025` |
| `WorktreeState` | `enum { HasExistingPr { pr_number: u64 }, NoPrWithPushedBranch, NoPrWithUnpushedLocalDiff, NoPrClean }` | 作業ツリー引き継ぎ 3 分岐＋クリーン状態の網羅列挙 | `REQ-WS-021`〜`REQ-WS-023` |
| `WorktreePolicy` | `enum { HandoverOrEscalate, EscalateOnly }` | 未 push 差分残存時のポリシー | `REQ-WS-023` |
| `OrcaWorkerStatus` | `enum { Working, Idle, Completed, Errored, QuotaPaused }` | Orca 側状態の網羅列挙 | `REQ-WS-015`, `REQ-WS-016` |

### 2.3 集約・エンティティ・状態機械

#### 主要集約とエンティティ

- **`SchedulerState`**（最上位集約）：
  - `pools: Vec<RepoPool>`（`RepoId` の一意性を保持）
  - `host_budget: GlobalHostBudget`
  - `global_paused: bool`
  - `next_epoch: FencingEpoch`
- **`RepoPool`**（リポジトリ隔離境界）：
  - `repo_id: RepoId`
  - `max_workers: MaxWorkers`
  - `slots: Vec<WorkerSlot>`（要素数は常に `<= max_workers`）
  - `global_queue: GlobalPriorityQueue`
  - `tasks: Vec<Task>`
  - `paused: bool`
- **`Task`**：
  - `id: TaskId`、`state: TaskState`、`priority: PriorityTier`、`override_priority: Option<PriorityTier>`
  - `blocked_by: Vec<TaskId>`、`pr_number: Option<u64>`
  - `active_lease: Option<Lease>`、`retry: RetryTracker`、`last_source_seq: u64`（冪等化用）
- **`WorkerSlot`**：
  - `worker_id: WorkerId`、`state: WorkerSlotState`、`current_task: Option<TaskId>`、`local_deque: LocalDeque`
- **`LocalDeque`**：ワーカー固有の有界 FIFO/LIFO キュー（追撃修正・レビュー対応・派生子タスク）。
- **`GlobalPriorityQueue`**：`PriorityTier` 昇順、同一 tier 内は投入順で取り出す有界優先キュー。
- **`Lease`**：`worker_id`、`task_id`、`epoch: FencingEpoch`、`last_activity_at: TimestampSecs`、`grace_deadline: Option<TimestampSecs>`。
- **`RetryTracker`**：`attempts: AttemptCount`、`limit: RetryLimit`、`backoff_secs: Vec<DurationSecs>`、`next_retry_at: Option<TimestampSecs>`。
- **`GlobalHostBudget`**：`kern_num_files_ratio_permille: Permille`、`max_kern_num_files_permille: Permille`、`active_lean_builds: u16`、`max_lean_builds: u16`、`active_apalache_runs: u16`、`max_apalache_runs: u16`。

#### `TaskState` 状態遷移表

| 現在状態 | トリガ / イベント | ガード条件 | 遷移先状態 | 主な `DomainEffect` |
| --- | --- | --- | --- | --- |
| `Blocked` | GitHub 同期 | 全 `blocked_by` が `Completed` | `Queued` | なし |
| `Queued` | スケジューリング評価 | 空き枠あり・`!paused`・ホスト資源余裕あり・`blocked_by` 空 | `Assigned` | `SpawnWorker` または `ResumeWorker`（新 `epoch`） |
| `Assigned` | PR の Merge Queue 投入観測 | `epoch` 一致 | `InMergeQueue` | リース解放（`WorkerSlot` → `Idle`） |
| `Assigned` | 完了報告受信 | 最新 `epoch` 一致 | `Completed` | リース解放（`WorkerSlot` → `Idle`） |
| `Assigned` | 失敗 / ハートビート失効 / fast-fail | `attempts + 1 < limit` | `Cooldown` | `InterruptWorker`（旧ワーカー）、バックオフ設定 |
| `Assigned` | 失敗 / ハートビート失効 / fast-fail | `attempts + 1 >= limit` | `Escalated` | `InterruptWorker`、`NotifyLieutenant` |
| `Assigned` | 禁止操作 5 領域要求 / 引き継ぎ不能未 push 差分 | 無条件 | `Escalated` | `NotifyLieutenant`（原因サマリ） |
| `InMergeQueue` | Merge Queue マージ完了観測 | なし | `Completed` | なし |
| `InMergeQueue` | Merge Queue 脱落・エラー観測 | `attempts + 1 < limit` | `Queued`（`MergeQueueRecovery`） | 最高優先度で再投入（必要時 `Cooldown` 経由） |
| `InMergeQueue` | Merge Queue 脱落・エラー観測 | `attempts + 1 >= limit` | `Escalated` | `NotifyLieutenant` |
| `Cooldown` | 時刻進行（`now >= next_retry_at`） | `blocked_by` 空 | `Queued` | なし |
| 任意（非 `Completed`） | `worksteal exclude` | なし | `Excluded` | 進行中ならリース解除・`InterruptWorker` |
| `Excluded` | 除外解除 | `blocked_by` 空 / 未解決 | `Queued` / `Blocked` | なし |

#### `WorkerSlotState` 状態遷移表

| 現在状態 | トリガ | 遷移先状態 | 備考 |
| --- | --- | --- | --- |
| `Idle` | タスク割当 / スティーリング確定 | `Busy` | `Lease` と新 `FencingEpoch` を付与 |
| `Busy` | PR の Merge Queue 投入または完了報告（最新 `epoch`） | `Idle` | `Lease` を解放し次タスク着手可能 |
| `Busy` | 複合ハートビート失効または fast-fail（429 / `QuotaPaused` / `Errored`） | `Faulted` | 進行中タスク＋`LocalDeque` 残タスクをスティーリング対象へ解放 |
| `Busy` | `pause` 指示（稼働中タスク完了待ち） | `Draining` | 新規割当停止 |
| `Faulted` | 健全性回復・再登録 | `Idle` | クリア後に再利用可能 |

### 2.4 中核判定器・遷移関数のシグネチャ設計

すべての状態遷移は `SchedulerState` の純粋メソッド（`&mut self`）として集約し、`Result<TransitionOutcome, DomainError>`（`TransitionOutcome = { events: Vec<DomainEvent>, effects: Vec<DomainEffect> }`）を返す。

```rust
pub fn apply_github_sync(
    &mut self,
    repo_id: &RepoId,
    snapshot: GitHubSyncSnapshot,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_entered(
    &mut self,
    repo_id: &RepoId,
    pr_number: u64,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_ejected(
    &mut self,
    repo_id: &RepoId,
    pr_number: u64,
    reason: EjectionReason,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn evaluate_heartbeat(
    &mut self,
    repo_id: &RepoId,
    worker_id: &WorkerId,
    signal: CompositeHeartbeatSignal,
    policy: &HeartbeatPolicy,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn schedule_and_steal(
    &mut self,
    repo_id: &RepoId,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_fencing_and_complete(
    &mut self,
    repo_id: &RepoId,
    task_id: TaskId,
    reported_epoch: FencingEpoch,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn decide_worktree_handover(
    worktree_state: WorktreeState,
    policy: WorktreePolicy,
    existing_worktree_handover_safe: bool,
) -> WorktreeHandoverDecision;

pub fn check_action_authority(
    action: RequestedAction,
) -> AuthorityDecision;
```

- `apply_github_sync` と Webhook 由来の遷移は同一の冪等マージ関数（`reconcile_task_state`）を経由し、古い世代や重複イベントを無害に吸収する（`REQ-WS-010`）。
- `decide_worktree_handover` は純粋関数として 3 分岐（`HasExistingPr` → 新規 child worktree、`NoPrWithPushedBranch` → 新規 child worktree、`NoPrWithUnpushedLocalDiff` → 既存 worktree 引き継ぎまたは `Escalated`）を決定する（`REQ-WS-021`〜`REQ-WS-023`）。
- `check_action_authority` は `RestrictedAction` の 5 領域を検出した瞬間に無条件で `AuthorityDecision::Escalate(reason)` を返す（`REQ-WS-004`, `REQ-WS-025`）。

---

## 3. 形式検証および Lean 4 定理証明設計

### 3.1 Lean 4 証明対象 5 定理（Aeneas 抽出モデル）

`worksteal-domain` から Charon / Aeneas で抽出した Lean 4 関数に対し、抽象化関数 `abs : RustSchedulerState → SpecState` を定義して以下 5 定理を証明する（`REQ-WS-027`）。

| 定理名 | 数学的主張 | 対応要求 |
| --- | --- | --- |
| `no_double_assignment` | 任意の到達可能状態において、同一の `TaskId` を `current_task` または有効な `Lease` として保持する `Busy` ワーカーは高々 1 つである（二重割当 0）。 | `REQ-WS-014` |
| `repo_worker_cap_preserved` | 任意の `RepoPool` において、`Busy` 状態のワーカー数は常に `pool.max_workers` 以下であり、他リポジトリのワーカーが越境割当されない。 | `REQ-WS-005`, `REQ-WS-006` |
| `stale_epoch_rejected` | `reported_epoch != task.active_lease.epoch` である任意の完了報告・状態更新・push 検証は必ず `Err(DomainError::StaleEpoch)` を返し、状態 `SchedulerState` を一切変更しない。 | `REQ-WS-018`, `REQ-WS-019` |
| `blocked_task_never_assigned` | `task.blocked_by` に `Completed` でない依存タスクが 1 件以上存在する限り、当該タスクは `Assigned` 状態へ遷移しない。 | `REQ-WS-008` |
| `poison_pill_escalates` | `task.retry.attempts >= task.retry.limit` に到達した失敗遷移の後、当該タスクの状態は必ず `TaskState::Escalated` となり `NotifyLieutenant` 副作用が生成される。 | `REQ-WS-024` |

### 3.2 CI ゼロゲート（Lean 4 / Aeneas）

CI では以下の 4 指標すべてが **0** であることを必須ゲートとする。

1. **生成物ドリフト = 0**：`worksteal-domain` を Charon → Aeneas で再抽出した結果とコミット済み Lean ファイルの差分が 0。
2. **`lake build` 警告 = 0**：ビルド警告をエラー扱いとし、警告 0 で通過。
3. **`sorry` = 0**：証明ファイル群に `sorry` / `admit` が 0 件。
4. **公理監査 = 標準 3 公理のみ**：`#print axioms` 検査により、依存公理が `{propext, Classical.choice, Quot.sound}` の部分集合であること（カスタム公理や SMT 信頼公理の混入 0）。

### 3.3 clean-room Quint 仕様汚染防止と Veil / Aeneas 環境分離

- **仕様汚染防止（clean-room 原則）**：段 1 で記述する `specs/quint/*.qnt` は [docs/spec/srs.md](../spec/srs.md) および `features/*.feature` のみから記述し、Rust 実装のコードを写し取らない（`REQ-WS-028`）。
- **ツールチェイン完全分離**：仕様側（Veil → Lean）と実装側（Charon / Aeneas → Lean）は要求する Lean バージョンが異なるため、以下のようにディレクトリ・`lean-toolchain`・CI ジョブを完全分離する。

```text
verification/
  quint/                 # Quint 仕様 (.qnt)、ミュータント、Gherkin 対応 quint test
  lean-veil/             # 仕様側 Lean（Veil 専用 lean-toolchain・lakefile）
  lean-aeneas/           # 実装側 Lean（Aeneas 専用 lean-toolchain・lakefile・5 定理証明）
```

---

## 4. Imperative Shell（`worksteal-runtime` / `worksteal-cli` / `worksteal-lint`）設計

### 4.1 単一イベントループと外部境界アダプタ

`worksteal-runtime` は単一ライター原則に基づき、すべての入力（ローカル Webhook、定期 GraphQL ポーリング、ハートビートタイマー、CLI コマンド、`SIGHUP` 設定再読込）を 1 本の有界チャネル経由で単一イベントループへ集約する。イベントループは `worksteal-domain` の純粋遷移関数を呼び出し、SQLite WAL へ状態を原子コミットした後、`--dry-run` でなければ `DomainEffect` を外部アダプタへ非同期ディスパッチする。

| アダプタ | 責務 | 境界防御・障害時挙動 |
| --- | --- | --- |
| `GitHubGraphQlAdapter` | Issue・ラベル・sub-issue・`blocked by`・Open PR・Merge Queue の定期一括取得 | 生 JSON を境界で型変換（PBT 対象）。タイムアウト・レート制限時は指数バックオフ。 |
| `LocalWebhookServer` | `127.0.0.1` 限定で既存 Orca GitHub イベント連携からの転送を受信 | 共有シークレット HMAC 検証、最大ボディサイズ超過即拒否、生ペイロード PBT 対象。 |
| `OrcaCliAdapter` | `orca` CLI によるワーカー状態取得、起動・再開・中断通知（`InterruptWorker`） | 引数インジェクション防止（シェル非経由 `Command::new`）、タイムアウト厳守。 |
| `GitWorktreeAdapter` | リモート PR ブランチ取得、新規 child worktree 作成、未 push / 未コミット差分検査 | 元 worktree 非接触原則、`git push --force` 禁止、差分検査不能時は安全側（`Escalated`）へ倒す。 |
| `HostBudgetMonitor` | macOS `sysctl kern.num_files`、`heavy-queue status`、Lean / Apalache プロセス数観測 | 読み取り専用。取得失敗時は安全側（新規割当抑止）へ倒す。 |
| `LieutenantNotifier` | `Escalated` 事案の原因サマリをリポジトリ担当中将へ送信 | 送信失敗時は再送キューで保持。秘密情報・トークンを含めない。 |
| `PrometheusMetricsServer` | `127.0.0.1` 限定で `GET /metrics` を公開 | 読み取り専用。メトリクスラベルへ機密値を入れない。 |

### 4.2 永続ストア設計（SQLite WAL）

#### 採用根拠
`launchd` 常駐の単一ホストデーモンにおいて、外部 DB サーバを増やさずに ACID トランザクション、クラッシュ耐性、`FencingEpoch` の単調増加永続化、および再起動復元を満たす最小構成として SQLite（`journal_mode = WAL`、`synchronous = FULL`、`foreign_keys = ON`）を採用する（`REQ-WS-033`）。

#### テーブル概要

| テーブル名 | 主キー / 制約 | 保持内容 |
| --- | --- | --- |
| `scheduler_meta` | `id = 1 CHECK (id = 1)` | `next_epoch INTEGER NOT NULL`（単調増加カウンタ）、`global_paused INTEGER NOT NULL`、`config_hash TEXT NOT NULL` |
| `repo_state` | `repo_id TEXT PRIMARY KEY` | `paused INTEGER NOT NULL`、`last_sync_at INTEGER` |
| `tasks` | `(repo_id, task_id) PRIMARY KEY` | `state TEXT`、`priority_tier INTEGER`、`override_priority INTEGER`、`pr_number INTEGER`、`blocked_by_json TEXT`、`attempts INTEGER`、`next_retry_at INTEGER`、`last_source_seq INTEGER` |
| `leases` | `(repo_id, task_id) PRIMARY KEY` | `worker_id TEXT NOT NULL`、`epoch INTEGER NOT NULL UNIQUE`、`worktree_path TEXT`、`last_activity_at INTEGER`、`grace_deadline INTEGER` |
| `local_deques` | `(repo_id, worker_id, seq) PRIMARY KEY` | `task_id TEXT NOT NULL`、`enqueued_at INTEGER NOT NULL` |
| `webhook_dedup` | `delivery_id TEXT PRIMARY KEY` | `received_at INTEGER NOT NULL`、`payload_hash TEXT NOT NULL`（保持期間経過で自動刈り込み） |
| `audit_events` | `id INTEGER PRIMARY KEY AUTOINCREMENT` | `occurred_at INTEGER`、`repo_id TEXT`、`task_id TEXT`、`epoch INTEGER`、`event_type TEXT`、`summary TEXT` |

#### トランザクション境界と旧 `epoch` 排他
- 状態遷移、リース更新、`next_epoch` 加算、および `audit_events` 追記は必ず単一トランザクション内で原子コミットする。
- `leases` の更新・完了報告は `WHERE repo_id = ? AND task_id = ? AND epoch = ?` の条件付き更新とし、一致行 0 件の場合は `StaleEpoch` として拒否する。
- デーモン再起動時は `scheduler_meta.next_epoch` をそのまま復元し、クラッシュ直前に発行された `epoch` 以下の値が再発行されることを構造的に防止する。

### 4.3 `syn` AST リンタ（`worksteal-lint`）検査ルール

| ルール ID | 対象クレート | 検査内容 |
| --- | --- | --- |
| `WS-LINT-001` | `worksteal-domain` | `std::io`, `std::fs`, `std::net`, `std::process`, `std::env`, `std::time` の import / 呼び出し禁止 |
| `WS-LINT-002` | `worksteal-domain` | `Cell`, `RefCell`, `UnsafeCell`, `Mutex`, `RwLock`, `Atomic*`, `Rc`, `Arc` の使用禁止 |
| `WS-LINT-003` | `worksteal-domain` | `unsafe` ブロック・`unsafe fn`・`unsafe impl` の禁止 |
| `WS-LINT-004` | `worksteal-domain` | `f32` / `f64` 型の使用禁止 |
| `WS-LINT-005` | `worksteal-domain` | `dyn ` トレイトオブジェクトの禁止 |
| `WS-LINT-006` | 全クレート | 許可コメントなき `#[allow(...)]` による lint 抑制、および本番コードでの `unwrap()` / `expect()` / `todo!()` の禁止（テストコードを除く） |
| `WS-LINT-007` | `worksteal-runtime` | `git push --force` / `-f` 等の破壊的コマンド引数の埋め込み禁止 |
| `WS-LINT-008` | 全クレート | 1 公開ドメイン型につき 1 ファイル規約（肥大ファイル抑止） |

### 4.4 MBT・PBT 検証境界設計

- **ITF 1:1 MBT リプレイハーネス**（`worksteal-runtime` テストスイート）：
  - Quint シミュレータ（`quint run --out-itf` / `--mbt`）が出力した JSON トレースを 1 ステップずつ読み込み、インメモリ／一時 SQLite WAL 上の `worksteal-runtime`＋`worksteal-domain` へ再生する。
  - 各ステップ終了後、抽象化関数を通じて観察可能な状態（割当タスク集合、ワーカー状態、最新 `epoch`、`Escalated` 集合、キュー優先順）が ITF トレースの期待状態と 1:1 で一致することを検証する（`REQ-WS-029`）。
- **境界 PBT（Property-Based Testing）**：
  - **YAML 設定 PBT**：構文破損、アンカー爆弾、未知キー、型不一致、負数／ゼロ、禁止モデル混入、重複リポジトリに対してパニックせず確実に検証エラーを返すこと（詳細は [config-schema.md](config-schema.md) 第 5 章）。
  - **生 Webhook ペイロード PBT**：不正署名、巨大ボディ、欠損フィールド、重複・順序逆転イベント列に対してパニックせず冪等収束すること。
  - **GitHub GraphQL JSON PBT**：null 混入、空ページ、異常な DAG 循環参照（`A blocked by B` かつ `B blocked by A`）に対してパニックせず安全に `Blocked` / `Escalated` へ収束すること。
