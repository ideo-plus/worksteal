# ドメインモデルおよびクレート境界設計：`worksteal`

> 言語: [English](domain-and-crates.md) | **日本語**
>
> 本書は英語正本（[domain-and-crates.md](domain-and-crates.md)）の日本語訳である。両版に差異がある場合は、英語正本である [domain-and-crates.md](domain-and-crates.md) を優先する。

- 対象リポジトリ：`https://github.com/ideo-plus/worksteal`
- 関連 Issue：`https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9`（親 Issue：`https://github.com/ideo-plus/worksteal/issues/1`）
- 上流要求正本：[docs/spec/srs.md](../spec/srs.md)
- 設定スキーマ仕様：[docs/design/config-schema.md](config-schema.md)

---

## 1. クレート構成と依存方向

本システムは Functional Core（純粋ドメイン層）と Imperative Shell（副作用・実行・検証ツール層）を物理クレート境界で分離する。依存関係は常に Shell から Core への単方向のみを許可し、Core が外部クレートや OS 資源へ依存することを構造的に禁止する。

```mermaid
flowchart TB
    CLI["worksteal-cli\n(CLI / launchd エントリポイント / verify-epoch / --dry-run 出力)"]
    RT["worksteal-runtime\n(Imperative Shell: 単一イベントループ / 境界パーサ・インターン変換 / ポート・アダプタ / SQLite WAL)"]
    DOM["worksteal-domain\n(Functional Core: 純粋 Rust・整数キー・非 String / Aeneas・Lean 4 抽出対象)"]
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
| `worksteal-domain` | 整数キー・Domain Primitive、集約（`RepoPool` 粒度）、状態機械、スケジューリング・スティーリング・ハートビート・フェンシング・権限境界の純粋判定器 | `core` / `alloc`（非 I/O・非 `String` サブセットのみ） | Charon / Aeneas → Lean 4（7 定理、`sorry 0`）、単体テスト、`worksteal-lint` |
| `worksteal-runtime` | 単一イベントループ、`worksteal.yaml` ローダ・境界検証（`owner/repo`・`WorkerId`・ULID 生成および 26 文字 Crockford Base32 ⇔ `TaskKey { hi, lo }` 双方向変換・禁止モデル判定・文字列⇔整数キーインターン変換）、SQLite WAL 永続化（Transactional Outbox 含む）、ポートトレイトおよび外部アダプタ群 | `worksteal-domain`、非同期ランタイム、SQLite、HTTP/YAML パーサ | Quint ITF 1:1 MBT、PBT（YAML / Webhook / GraphQL JSON / ULID 境界）、`worksteal-lint` |
| `worksteal-cli` | 実行ファイル `worksteal`。20 サブコマンド（`lexopt 0.3.2`、1 コマンド 1 解析ファイル）：`daemon`（`--observe`／`--dry-run`）、管理サブコマンド（`enqueue`［複数 Issue 束ね投入 `--issues 101,102 [--parent-issue 100]` 対応］ / `exclude` / `unexclude` / `reprioritize` / `complete-task` / `recover-task` / `pause` / `resume` / `reload` / `status`［`--offline` は DB の読み取り専用］）、ワーカー・フック向けフェンシングサブコマンド（`verify-epoch` / `report-complete` / `report-status [--request-action]`）、運用補助（`validate-config` / `doctor` / `launchd-plist`［`--path` 必須］ / `acknowledge-orca-run`［`orca_run_changed` で止まった後のオフラインの回復。デーモン停止中に旧ワーカーの不在・終了と作業ツリーを照合する。全件確定後に今の Run と監査を記録し、必要なゲート記録は再試行する］ / `confirm-not-started` / `events`［監査行を読み取り専用で読む］）。終了コードは 0 成功・1 ドメインの拒否・2 設定エラー・3 実行環境の異常（デーモン不在・期限切れ・版ずれ・`DryRun`）・64 使い方の誤り。出力はすべて `Write` 引数へ書く | `worksteal-runtime`、`worksteal-domain`、`lexopt` | 実バイナリの E2E（`tests/e2e/`：SC-026 dry-run・SC-027 pause/resume・SC-034 秘密非露出・終了コード・pre-push 防護からの `verify-epoch`〔`--dry-run` と本番の既定のソケット〕・`plutil -lint`・`doctor` の正常系・`acknowledge-orca-run` の回復・`report-status --request-action`／`recover-task`／`unexclude` の一気通貫）、SC-033 必須関門の配線試験、`worksteal-lint` |
| `worksteal-lint` | `syn` クレートを用いた独自 AST リンタ。Functional Core 制約（Aeneas 適合制約を含む）およびリポジトリ設計規約を CI で機械強制する | `syn`、`walkdir` 等の解析用クレートのみ | リンタ自身の正負テスト（違反コードを確実に検出） |

**段 3e-2（Issue #47）完了時点の検証鎖**：SC-001〜SC-043 の 43 シナリオは、Quint の `run scNNN…Test`（`sc008And009…`・`sc012To014…` のように複数の SC を名前で束ねる）か Rust の試験関数 `sc_NNN_…` の少なくとも一方に結び付く。`scripts/docs_consistency/sc_test_mapping.py` が `check_docs_consistency.py` の一部としてこれを機械照合し、存在しない番号を名乗る試験を誤りにし、`verification/quint/README.md` の「Quint モデル外」の一覧（SC-022・SC-023・SC-024・SC-033・SC-034）には Rust の試験を必須とする。照合器の負の対照は `scripts/tests/` にあり、`check_pr.sh` と CI の Docs ジョブで走る。SC-035 の Run 変更時の旧担当照合、作業ツリー・配送の確定、停止中の Orca 呼び出し境界は Shell の実 SQLite・モック Orca 試験で検査する。既存 Quint はこの経路をモデル化していない。SC-018 も、Quint・MBT が検査するのは `Escalated` への遷移・理由・通知 1 件・差分保全だけで、通知本文の作業ツリーのパス、生成時の宛先・経路への固定、配送の保留と試行の非消費は Shell の試験（`tests/shell/sc018_notice_scenarios.rs`・`tests/orca_adapter.rs` の `sc_018_*`）で検査する（`verification/quint/README.md` §3.3）。SC-007 の 429・クォータ停止の 2 行は、ドメイン・MBT・モックで検証し、実アダプタでは検出しない（誤検出のない検出元が Orca にないため。設計 N3）。

---

## 2. Functional Core（`worksteal-domain`）設計

### 2.1 Charon / Aeneas 適合制約

`worksteal-domain` は Charon で LLBC へ抽出し、Aeneas で Lean 4 の純粋関数へ自動翻訳する対象である（`REQ-WS-027`）。したがって以下の制約をクレート全体で厳守し、`worksteal-lint` で機械強制する。

1. **I/O および環境依存の完全禁止**：`std::io`、`std::fs`、`std::net`、`std::process`、`std::env`、`std::time::SystemTime` / `Instant` の使用を禁止する。時刻はすべて呼び出し元から `TimestampSecs` 値として渡す。
2. **文字列型および文字列操作の完全禁止**：`alloc::string::String`、`str`、`to_ascii_lowercase`、`contains`、`split` 等の文字列処理は Charon / Aeneas の標準 3 公理翻訳を破綻させるため、`worksteal-domain` 内での使用を全面禁止する。識別子は不透明整数キーおよび純粋整数構造体・ラッパ（`RepoKey(u32)`、`WorkerKey(u32)`、`TaskKey { hi: u64, lo: u64 }`［ULID 128 bit 表現］、`IssueNumber(u64)`、`PrNumber(u64)`）のみを扱い、`owner/repo` 形式検証・`WorkerId` ASCII 検証・ULID（26 文字 Crockford Base32・先頭文字 `'0'..='7'` の 128 bit 範囲）生成／厳格検証・`ModelName` 禁止モデル判定および文字列⇔整数キーの双方向変換は Imperative Shell（`worksteal-runtime` の境界パーサ＋PBT）が担う。
3. **ロック・同期プリミティブおよび内部可変性の完全禁止**：`Cell`、`RefCell`、`UnsafeCell`、`Mutex`、`RwLock`、`Atomic*`、`Rc`、`Arc` を禁止する。状態更新は排他可変参照 `&mut self` で記述し、Aeneas の借用翻訳に委ねる。
4. **`unsafe` の完全禁止**：クレート先頭に `#![forbid(unsafe_code)]` を置き、FFI や生ポインタを一切使わない。
5. **浮動小数点の完全禁止**：`f32` / `f64` を禁止する。`kern.num_files` 使用率などの比率は千分率 `Permille`（`u16`, `0..=1000`）で表現する。
6. **静的ディスパッチ・明示的インデックスループ・単一 `&mut RepoPool` 粒度**：`dyn Trait`、高階クロージャ、`Iterator` コンビネータ（`.iter().any()` 等）、および内部で `unsafe` やクロージャを用いる高水準スライス操作（`slice::sort`、`sort_unstable`、`Vec::dedup`、`slice::binary_search`、`slice::contains` 等）を禁止する。集合操作は不変スライスに対する明示的インデックス `while` ループの小粒ヘルパ関数（`normalize_issue_list`［挿入ソート＋隣接重複除去］、`has_common_issue`［2 ポインタ走査］、`filter_internal_blockers`、`all_issues_closed`）へ分離し、`pool.tasks.push(...)` などの配列変更より前の読み取り専用フェーズで全排他性検査を完了させることで Aeneas の借用翻訳と Lean 4 補題分割を簡潔に保つ。Lean 4 証明対象の遷移関数は単一 `&mut RepoPool` を受け取るフラットな粒度へ分割し、`RetryPolicy` や `HeartbeatPolicy` は各 `Task` に複製せずリポジトリ単位の不変参照として渡す。
7. **チェック付き整数算術**：`FencingEpoch` 加算、バックオフ時刻計算、スロット計数はすべて `checked_add` / `checked_sub` / `saturating_add` を用い、算術オーバーフローによるパニックや巻き戻しを不可能にする。
8. **純粋データによる入出力（Command / Event / Effect）**：外部からの入力は `DomainCommand`、状態変化の事実は `DomainEvent`、実行すべき副作用の要求は `DomainEffect` として純粋データで返す。

### 2.2 Domain Primitive（値オブジェクト）一覧

#### Functional Core（`worksteal-domain`）内の値オブジェクト（すべて整数・列挙型ベース）

| 型名 | 内部表現 | 不変条件・生成時検証 | 対応要求 |
| --- | --- | --- | --- |
| `RepoKey` | `u32` | 不透明リポジトリ整数キー（`>= 1`、`worksteal-runtime` のインターン表が発行） | `REQ-WS-005` |
| `TaskKey` | `struct { hi: u64, lo: u64 }` | ULID（128 bit）の純粋整数表現（上位 64 bit・下位 64 bit）。`(hi, lo)` の辞書順比較が ULID 時系列順と完全一致。Shell 表現は 26 文字 Crockford Base32。既存重複時は `Err(DomainError::DuplicateTaskKey)` | `REQ-WS-008`, `REQ-WS-009`, `REQ-WS-033`, `REQ-WS-034` |
| `IssueNumber` | `u64` | GitHub Issue 番号の単純整数ラッパ（`>= 1`） | `REQ-WS-008`, `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036`, `REQ-WS-037` |
| `PrNumber` | `u64` | GitHub PR 番号の単純整数ラッパ（`>= 1`） | `REQ-WS-012`, `REQ-WS-034`, `REQ-WS-037` |
| `WorkerKey` | `u32` | 不透明ワーカー整数キー（`>= 1`、`worksteal-runtime` のインターン表が発行） | `REQ-WS-005` |
| `FencingEpoch` | `u64` | `>= 1`。`checked_next()` で単調増加し、`u64::MAX` 到達時はエラー | `REQ-WS-018`, `REQ-WS-019` |
| `MaxWorkers` | `u16` | `1..=64` の有界正整数 | `REQ-WS-006` |
| `DurationSecs` | `u64` | 非負秒数（タイムアウト用は `>= 1` を別コンストラクタで強制） | `REQ-WS-017`, `REQ-WS-024` |
| `TimestampSecs` | `u64` | UNIX エポック秒の純粋値。比較・差分はチェック付き算術 | `REQ-WS-015`, `REQ-WS-017` |
| `Permille` | `u16` | `0..=1000`（`500` = 50.0%） | `REQ-WS-007` |
| `RetryLimit` | `u8` | `1..=10`（既定 `3`） | `REQ-WS-024` |
| `AttemptCount` | `u8` | `0..=u8::MAX`。加算は `saturating_add(1)` で飽和し、上限超過時は安全側 `Escalated` へ倒す | `REQ-WS-024` |
| `PriorityTier` | `enum { MergeQueueRecovery = 0, StalePrRecovery = 1, BugFirst = 2, Normal = 3 }` | 数値が小さいほど高優先（厳格全順序） | `REQ-WS-011` |
| `RestrictedAction` | `enum { ForcePush, BranchProtectionChange, DesignApproval, CiWorkflowChangeApproval, ExternalRepoOperation }` | 禁止操作 5 領域の網羅列挙（`ForcePush` は履歴破壊を伴うブランチ削除を包含） | `REQ-WS-004`, `REQ-WS-025` |
| `WorktreeState` | `enum { HasExistingPr { pr_number: PrNumber }, NoPrWithPushedBranch, NoPrWithUnpushedLocalDiff, NoPrClean }` | 作業ツリー引き継ぎ 3 分岐＋クリーン状態の網羅列挙 | `REQ-WS-021`〜`REQ-WS-023` |
| `WorktreePolicy` | `enum { HandoverOrEscalate, EscalateOnly }` | 未 push 差分残存時のポリシー | `REQ-WS-023` |
| `OrcaWorkerStatus` | `enum { Working, Idle, Completed, Errored, QuotaPaused }` | Orca 側状態の網羅列挙 | `REQ-WS-015`, `REQ-WS-016` |

#### Imperative Shell（`worksteal-runtime`）境界の文字列検証型とインターン変換
- `TaskUlid`（26 文字・Crockford Base32 文字集合・先頭文字 `'0'..='7'` の 128 bit 範囲を厳格検証＋PBT、`Clock`＋単調乱数生成器で生成した正規化大文字 ULID 文字列 ⇔ `TaskKey { hi: u64, lo: u64 }`）
- `MonotonicUlidGenerator`（上位 48 bit をミリ秒時刻、下位 80 bit を `getrandom` 由来の乱数とし、時刻が前回以下なら乱数部に 1 を足して厳密に増加させる。乱数部の桁あふれは `MonotonicOverflow` で Fail-First。再起動時は既存の最大 `TaskKey` から再開する。`ulid` クレートは使わない）
- `RepoId`（`owner/repo` 形式検証）⇔ `RepoKey(u32)`
- `WorkerId`（1〜128 バイトの表示可能 ASCII 識別子検証）⇔ `WorkerKey(u32)`
- `KeyInternTable`（`RepoId ⇔ RepoKey`・`WorkerId ⇔ WorkerKey` の双方向表。新しいキーは既存最大 + 1 で発行し、`WorkerKey` はプールをまたいで一意。`CoreGateway` が所有する）
- `ModelName`（リポジトリ設定の `forbidden_models` パターン［任意・既定 `[]`］と `allowed_models` が大文字小文字無視グロブ照合で交差する場合に `CFG_FORBIDDEN_MODEL` で拒否する汎用検証。特定モデル名のハードコードは行わない）

### 2.3 集約・エンティティ・状態機械

#### 主要集約とエンティティ

- **`SchedulerState`**（ルート集約：マルチリポジトリ調停）：
  - `pools: Vec<RepoPool>`（`RepoKey` 一意。`WorkerKey` はプールをまたいで一意）
  - `host_budget: GlobalHostBudget`
  - `global_paused: bool`
  - `next_epoch: FencingEpoch`
- **`RepoPool`**（リポジトリ隔離境界・Lean 4 証明対象単位）：
  - `repo_key: RepoKey`
  - `max_workers: MaxWorkers`
  - `slots: Vec<WorkerSlot>`（要素数は常に `<= max_workers`）
  - `global_queue: GlobalPriorityQueue`
  - `tasks: Vec<Task>`
  - `paused: bool`
- **`Task`**（1 タスク対複数 Issue・1 タスク対 0..1 PR の統一エンティティ）：
  - `key: TaskKey`（ULID 128 bit の純粋整数構造体 `TaskKey { hi: u64, lo: u64 }`。Shell・SQLite・CLI・ログの外部表現は 26 文字 Crockford Base32 ULID）
  - `linked_issues: Vec<IssueNumber>`（重複なし・昇順正規化済みの紐づく Issue 集合。親なし複数 Issue まとめ・親付き sub-issue まとめ・単独 Issue［通常 GitHub 自動同期時は 1 要素 `linked_issues = [n]`］・既存 PR 起点リカバリ・Issue 紐付けなしローカルタスクの全パターンをダミー親 Issue なしで統一表現する）
  - `parent_issue: Option<IssueNumber>`（親 Issue がある場合の任意参照。必須にしない）
  - `pr_number: Option<PrNumber>`（1 タスク＝0..1 PR）
  - `blocked_by_issues: Vec<IssueNumber>`（`linked_issues` 内の各 Issue が持つ未解決の `blocked by` 依存 Issue 集合。重複なし・昇順正規化済み。同一タスクの `linked_issues` 内に包含される Issue は自己依存・内部解決として扱い、`blocked_by_issues` に残さない）
  - `state: TaskState`、`priority: PriorityTier`、`override_priority: Option<PriorityTier>`
  - `excluded_locally: bool`、`excluded_by_label: bool`（直交する一時除外フラグ。主状態 `state` を破壊しない）
  - `pr_updated_at: Option<TimestampSecs>`、`pr_merged_at: Option<TimestampSecs>`（ローカル `Clock` 基準の観測時刻 `now` を記録）、`unclosed_issue_notified: bool`（PR マージ後の `linked_issues` クローズ照合と閉じ漏れ通知済み追跡）
  - `active_lease: Option<Lease>`、`retry: RetryTracker`、`last_webhook_observed_at: Option<TimestampSecs>`、`last_github_updated_at: Option<TimestampSecs>`、`last_observed_github_state: Option<ObservedGitHubState>`（`last_github_updated_at` 時点で最後に適用した観測状態。同一秒内の順位比較を `TaskState` から独立して行い、脱落後の遅延再送を冪等に吸収する。PR 付け替え時は `pr_updated_at` とともにリセットし、旧 PR の `pr_merged_at` と `unclosed_issue_notified` も持ち越さない）。PR の置き換えは `link_pr_to_task` の明示操作のみで行い、紐付け済み PR と異なる PR の観測は旧 PR の遅延観測を含めて破棄する。Merge Queue 在籍中（`InMergeQueue`）またはマージ済み PR を持つ（`AwaitingIssueClose`）タスクの別 PR への付け替えは拒否する
- **`WorkerSlot`**：
  - `worker_key: WorkerKey`、`state: WorkerSlotState`、`current_task: Option<TaskKey>`、`local_deque: LocalDeque`
- **`LocalDeque`**：ワーカー固有の有界キュー（追撃修正・レビュー対応・派生子タスク）。
- **`GlobalPriorityQueue`**：`PriorityTier` 昇順、同一 tier 内は投入順で取り出す有界優先キュー。
- **`Lease`**：`worker_key: WorkerKey`、`task_key: TaskKey`、`epoch: FencingEpoch`、`effective_activity_at: TimestampSecs`、`grace_deadline: Option<TimestampSecs>`。
- **`RetryTracker`**：`attempts: AttemptCount`、`next_retry_at: Option<TimestampSecs>`（`limit` と `backoff_secs` はリポジトリ単位の `&RetryPolicy` として外部から渡す）。`attempts` は正常完了（`Completed`）または担当 Orca Bot による手動復帰時に `0` へリセットし、失敗加算時は `saturating_add(1)` を用いる。
- **`RetryPolicy`**（リポジトリ単位）：`limit: RetryLimit`、`backoff_secs: Vec<DurationSecs>`（`backoff_secs.len() >= limit - 1`）。
- **`ExternalEscalationCause`**：Shell が外部の判定から持ち込む `Escalated` の原因（`RestrictedAction(RestrictedAction)` / `UnpushedDiffUnsafe`）。`escalate_task` は `EscalationReason` を直接受け取らず、この型から写すことで、ポイズンピル（`PoisonPill`）や閉じ漏れ（`UnclosedIssuesAfterMerge`）を Shell が偽造できないようにする。
- **`DomainError` の `SchedulerState` 層の変種**：`RepoHasBusyWorkers`（`Busy` ワーカーが残存するリポジトリの削除要求）と `PoolNotWellFormed`（`add_pool` で取り込むプールが `WellFormed` を満たさない）。
- **`GlobalHostBudget`**：`kern_num_files_ratio_permille: Permille`、`max_kern_num_files_permille: Permille`、`active_lean_builds: u16`、`max_lean_builds: u16`、`active_apalache_runs: u16`、`max_apalache_runs: u16`。いずれか 1 つでも上限到達時は全リポジトリ横断で新規タスク割当および新規ワーカー起動を抑止する（`REQ-WS-007`）。

#### `LocalDeque` のライフサイクル規則
1. **投入条件**：ワーカーが担当中の PR（マージキュー投入前）に対して発生した追撃修正・レビュー対応・派生子タスクを、当該ワーカーの `LocalDeque` へ積む。在籍中の `TaskState` は `Queued`（依存未解決なら `Blocked`）とし、`GlobalPriorityQueue` と二重在籍させない。例外として `escalate_task` で `Escalated` になったタスクは `LocalDeque` に残す（選択対象外）。`recover_escalated_task` で `Queued` に戻るときは `requeue_runnable_task` により `LocalDeque` 在籍のまま再投入し（`MergeQueueRecovery` なら `GlobalPriorityQueue` へ移す）、`complete_escalated_task` で `Completed` になるときはすべての `LocalDeque` から除く。
2. **選択優先順**：空きワーカーへの次タスク選択では、`GlobalPriorityQueue` に最高優先度 `MergeQueueRecovery` が存在する場合はそれを最優先する。それ以外では自身の `LocalDeque` 先頭（実行可能かつ非除外）を優先し、空であれば `GlobalPriorityQueue` から `StalePrRecovery` → `BugFirst` → `Normal` の順に選択する。
3. **PR の `InMergeQueue` 投入時**：担当ワーカーのリースを解放して `Idle` とする。`LocalDeque` に残る未着手の派生子タスクはそのまま次タスク候補として保持するか、同一 `RepoPool` 内の別 `Idle` ワーカーがいる場合は `GlobalPriorityQueue` へ昇格して並列処理可能にする。
4. **`Faulted` 発生時**：担当中タスクおよび `LocalDeque` に残る全タスクを当該ワーカーから切り離し、`GlobalPriorityQueue` へ移管して同一 `RepoPool` 内の空きワーカーによるスティーリング対象とする。

#### 複数 Issue 集約規則（`REQ-WS-034`〜`REQ-WS-037`）
1. **4 パターン統一表現と正規化**：`Task` は ULID サロゲートキー（Shell は 26 文字 Crockford Base32、Core は `TaskKey { hi: u64, lo: u64 }`）を持ち、`linked_issues: Vec<IssueNumber>`（重複除去・昇順ソート済み）と任意の `parent_issue: Option<IssueNumber>` で、(a) 親なし複数 Issue まとめ、(b) 親付き sub-issue まとめ、(c) 単独 Issue（通常 GitHub 自動同期時は `linked_issues = [n]`）、(d) 既存 PR 起点リカバリ（`pr_number = Some(p)`、`linked_issues` は PR に紐づく Issue 集合または空）をダミー親 Issue なしで統一表現する。`worksteal enqueue --repo <repo> --issues 101,102 [--parent-issue 100]` による複数 Issue の束ね投入と、Issue 指定なしのローカルタスク投入（`linked_issues = []`）の双方を同一構造で扱う。
2. **依存解決（`blocked_by_issues`）**：`linked_issues` 内すべての Issue が持つ `blocked by` 依存を集約し、同一タスクの `linked_issues` 内に包含される Issue は自己依存・内部解決として除外する。外部の未解決依存（GitHub 上で未 `CLOSED`）が 1 件でも残る間は `blocked_by_issues` が非空となり、タスクは `Blocked` を維持して着手不可とする。全件が `CLOSED`（またはタスク内包含）になったときにのみ `Queued` へ遷移可能となる。
3. **優先度継承**：タスクのベース優先度 `priority` は `linked_issues` 内の全 Issue のラベル・属性から最高優先度（例：1 件でも `bug_first_labels` 対象 Issue が含まれれば `BugFirst`）を継承する。ローカル優先度上書き（`override_priority`）が存在する場合は上書きを優先し、`MergeQueueRecovery` または `StalePrRecovery` が発生した場合は上位 Tier を優先する。
4. **PR マージ後クローズ照合**：PR マージ観測時またはワーカー完了報告時に `linked_issues` が空または全件 `CLOSED` であれば即座に `Completed` へ遷移する。1 件以上が未クローズであれば `TaskState::AwaitingIssueClose` へ遷移してローカル `Clock` 基準の観測時刻 `now` を `pr_merged_at = Some(now)` に記録し、リコンシリエーションで全件 `CLOSED` を確認した時点で `Completed` とする。`now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)` 経過後も 1 件以上が未クローズのまま残る場合は閉じ漏れとして担当 Orca Bot へ未クローズ Issue 一覧付きの `NotifyLieutenant` を発行し、`unclosed_issue_notified = true` を記録して閉じ漏れ黙殺と重複通知の双方を防ぐ。

#### `TaskState` 状態遷移表

`excluded_locally || excluded_by_label` が `true` の間、タスクは新規割当・スティーリングの対象外となるが、`TaskState` 自体は破壊されず、除外解除時に元の `TaskState` のまま自動復帰する。

| 現在状態 | トリガ / イベント | ガード条件 | 遷移先状態 | 主な `DomainEffect` |
| --- | --- | --- | --- | --- |
| `Blocked` | `GitHubObservation` 同期 | `blocked_by_issues` が空（全外部依存が `CLOSED`、タスク内包含は除外済み） | `Queued` | なし |
| `Queued` | `GitHubObservation` 同期 | 未解決の外部 `blocked_by_issues` が 1 件以上追加された | `Blocked` | なし |
| `Queued` | 滞留 PR 定期チェック | 関連 PR の無活動時間が `stale_pr_threshold_sec` 超過 | `Queued`（`StalePrRecovery` へ昇格） | なし |
| `Queued` | スケジューリング評価 | 空き枠あり（`Busy < max_workers`）・`!paused`・非除外・ホスト資源余裕あり・`blocked_by_issues.is_empty()` | `Assigned` | `SpawnWorker` または `ResumeWorker`（新 `epoch`） |
| `Assigned` | PR の Merge Queue 投入観測（`GitHubObservation`） | 観測 `pr_number` が対象タスクの `pr_number` と一致し、最新観測順序に反しないこと（`FencingEpoch` は GitHub イベント非保持のため不要） | `InMergeQueue` | リース解放（`WorkerSlot` → `Idle`） |
| `Assigned` | ワーカー完了報告受信 | `verify_fencing` 合格（`active_lease == Some(l)` かつ `l.epoch == reported_epoch`）かつ未クローズ `linked_issues` なし（`closed_issues` で全件確認） | `Completed` | リース解放（`WorkerSlot` → `Idle`）、`attempts = 0` リセット |
| `Assigned` | ワーカー完了報告受信 | `verify_fencing` 合格 かつ 未クローズの `linked_issues` が 1 件以上残存 | `AwaitingIssueClose` | リース解放（`WorkerSlot` → `Idle`）、`pr_merged_at = Some(now)`、`unclosed_issue_notified = false` |
| `Assigned` | PR マージ直接観測（`GitHubObservation`） | 観測 `pr_number` 一致、`linked_issues` 空または全件 `CLOSED` | `Completed` | リース解放（`WorkerSlot` → `Idle`）、`attempts = 0` リセット |
| `Assigned` | PR マージ直接観測（`GitHubObservation`） | 観測 `pr_number` 一致、未クローズの `linked_issues` が 1 件以上残存 | `AwaitingIssueClose` | リース解放（`WorkerSlot` → `Idle`）、`pr_merged_at = Some(now)`、`unclosed_issue_notified = false` |
| `Assigned` | 失敗 / ハートビート失効 / fast-fail | `attempts.saturating_add(1) < retry_policy.limit` | `Cooldown` | `InterruptWorker`（旧ワーカー）、バックオフ設定（`backoff_secs[attempts - 1]`） |
| `Assigned` | 失敗 / ハートビート失効 / fast-fail | `attempts.saturating_add(1) >= retry_policy.limit` | `Escalated` | `InterruptWorker`、`NotifyLieutenant` |
| `Completed`・`Escalated` 以外の全状態 | 禁止操作 5 領域要求 / 引き継ぎ不能未 push 差分（`escalate_task`） | 無条件 | `Escalated` | `InterruptWorker`（有効リースがある場合。リースを外し担当スロットを `Idle` へ戻す）、`NotifyLieutenant`（原因サマリ）。`attempts` と `next_epoch` は変えず、`next_retry_at = None`、`GlobalPriorityQueue` から除く（`LocalDeque` には残すが選択対象外。復帰時は `LocalDeque` 在籍のまま再投入、完了時は `LocalDeque` から除く） |
| `InMergeQueue` | Merge Queue マージ完了観測 | 観測 `pr_number` 一致、`linked_issues` 空または全件 `CLOSED` | `Completed` | `attempts = 0` リセット |
| `InMergeQueue` | Merge Queue マージ完了観測 | 観測 `pr_number` 一致、未クローズの `linked_issues` が 1 件以上残存 | `AwaitingIssueClose` | `pr_merged_at = Some(now)`、`unclosed_issue_notified = false` |
| `InMergeQueue` | Merge Queue 脱落・エラー観測 | `attempts.saturating_add(1) < retry_policy.limit` | `Cooldown`（解除後 `Queued`・`MergeQueueRecovery`） | バックオフ設定（即時再試行設定時は `Queued`） |
| `InMergeQueue` | Merge Queue 脱落・エラー観測 | `attempts.saturating_add(1) >= retry_policy.limit` | `Escalated` | `NotifyLieutenant` |
| `AwaitingIssueClose` | `GitHubObservation` / `verify_merged_issue_closures` | `linked_issues` 全件が GitHub 上で `CLOSED` | `Completed` | `attempts = 0` リセット、`unclosed_issue_notified = false` |
| `AwaitingIssueClose` | `GitHubObservation` / `verify_merged_issue_closures` | 1 件以上未クローズかつ `now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)` かつ `!unclosed_issue_notified` | `AwaitingIssueClose`（`unclosed_issue_notified = true`） | `NotifyLieutenant`（閉じ漏れ警告：未クローズ Issue 一覧・`TaskKey`・`PrNumber`） |
| `AwaitingIssueClose` | 担当 Orca Bot による手動完了指示（`complete_awaiting_task_manually`） | なし | `Completed` | `attempts = 0` リセット、`unclosed_issue_notified = false` |
| `Cooldown` | 時刻進行（`tick_cooldown`: `now >= next_retry_at`） | `blocked_by_issues.is_empty()` / 非空 | `Queued` / `Blocked` | なし |
| `Escalated` | 担当 Orca Bot による手動復帰指示（`recover_escalated_task`） | なし | `Queued` / `Blocked` | `attempts = 0` リセット、`Queued` なら `requeue_runnable_task` で再投入（`LocalDeque` 在籍中は二重在籍させない） |
| `Escalated` | 担当 Orca Bot による手動完了指示（`complete_escalated_task`） | なし | `Completed` | `attempts = 0` リセット、`unclosed_issue_notified = false`、`GlobalPriorityQueue` とすべての `LocalDeque` から除く |

`Escalated` のタスクは GitHub 観測で動かさない（Quint の `noRestrictedAutoActionInv` と整合）。直接入口の Merge Queue 投入（`on_merge_queue_entered`）とマージ（`on_merge_queue_merged`）は `ObservationIgnored` として破棄し、プールを変更しない。`apply_github_observation` の `Open`・`InMergeQueue`・`Merged`・`Ejected` 観測は、メタデータと依存（`blocked_by_issues`）の同期だけを適用し、主状態（`Escalated`）とリースなしを保つ。これにより、復帰（`recover_escalated_task`）の前に届いた新しい外部依存を取り込み、未解決依存のあるタスクを `Queued` にしない（`REQ-WS-008`）。PR が人の手でマージされた `Escalated` タスクは、担当 Orca Bot が `complete_escalated_task` で閉じる。`REQ-WS-037` の自動完了より `noRestrictedAutoActionInv` の自動解除禁止を優先する設計であり、担当 Orca Bot が完了を判断する際に未クローズ Issue の一覧を確認・警告表示する責務は段 3c/3e の Shell・CLI が負う。

#### `WorkerSlotState` 状態遷移表

| 現在状態 | トリガ | 遷移先状態 | 備考 |
| --- | --- | --- | --- |
| `Idle` | タスク割当 / スティーリング確定 | `Busy` | `Lease`（`effective_activity_at = now`）と新 `FencingEpoch` を付与 |
| `Busy` | PR の Merge Queue 投入、PR マージ直接観測、または完了報告（`verify_fencing` 合格） | `Idle` | `Lease` を解放し次タスク着手可能 |
| `Busy` | 複合ハートビート失効・fast-fail（429 / `QuotaPaused` / `Errored`）・または外部プロセスなしの `Idle`/`Completed` 放置確認後 | `Faulted` | 進行中タスク＋`LocalDeque` 残タスクを `GlobalPriorityQueue` へ解放 |
| `Busy` | `pause` 指示（稼働中タスク完了待ち） | `Draining` | 新規割当停止 |
| `Faulted` | 健全性回復・再登録 | `Idle` | クリア後に再利用可能 |

#### 複合ハートビート評価規則（`REQ-WS-015`〜`REQ-WS-017`）
1. **fast-fail（即時 `Faulted`）**：`OrcaWorkerStatus::QuotaPaused`（429 含む）または `Errored` を観測したとき、経過時間にかかわらず即座に `Faulted` とする（`QuotaPaused` の 429 は、実アダプタでは `worker-show` に誤検出のない検出元がないため観測しない。ドメイン・MBT・モックで検証する。設計 N3）。
2. **活動前進によるリース延長**：`OrcaWorkerStatus::Working` かつ作業ツリー内プロセス実行（`extend_on_worktree_process`）または `heavy-queue` 実行（`extend_on_heavy_queue`）を観測したティックでは、`Lease.effective_activity_at = now` へ前進更新し、`grace_deadline = None` としてリースを延長する。これにより長時間ビルド終了直後の誤失効を防ぐ。
3. **`Idle` / `Completed` 放置対策**：`Busy` 中に `OrcaWorkerStatus::Idle` または `Completed` かつ作業ツリー内プロセス・`heavy-queue` なしを観測した場合、`grace_deadline` が未設定なら `now + grace_period_sec` を設定し（即時リコンシリエーションで完了が確認できた場合は `Completed` へ遷移）、`grace_deadline` 超過後（`now > grace_deadline`）も未完了であれば `Faulted` と判定する。ちょうど期限の時刻（`now == grace_deadline`）では猶予タイマー単体による失効は起こさないが、独立した無活動タイマー（`now - effective_activity_at > inactivity_timeout`）は同じ時刻でも先に失効させうる。
4. **無活動タイムアウト**：外部プロセスなしの無活動経過時間 `now - effective_activity_at` が `inactivity_timeout_sec + grace_period_sec` を超過したときリース失効とし、`Faulted` へ遷移させる。

#### Webhook と定期 GraphQL ポーリングの統一観測と競合解決（`REQ-WS-010`）
Webhook と GraphQL の双方を共通観測型 `GitHubObservation` へ正規化し、単一の冪等遷移関数 `apply_github_observation` へ入力する。

```rust
pub enum ObservationSource {
    Webhook,
    GraphQlPoll,
}

pub struct GitHubObservation {
    pub source: ObservationSource,
    pub task_key: Option<TaskKey>,
    pub linked_issues: Vec<IssueNumber>,
    pub parent_issue: Option<IssueNumber>,
    pub base_priority: Option<PriorityTier>,
    pub blocked_by_issues: Vec<IssueNumber>,
    pub closed_issues: Vec<IssueNumber>,
    pub pr_number: Option<PrNumber>,
    pub fetch_started_at: TimestampSecs,
    pub github_updated_at: TimestampSecs,
    pub delivery_id_hash: Option<u64>,
    pub observed_state: ObservedGitHubState,
}
```

- **複数 Issue タスクの `worksteal-runtime` 集約契約**：
  - (a) 既存アクティブタスクに属する Issue / PR の観測は、`worksteal-runtime` が SQLite の `task_issues` / `tasks.pr_number` を引いて `task_key: Some(k)` を解決して渡す（`task_key: None` は新規タスク候補のみとし、既存アクティブ Issue と衝突する場合は `Err(DomainError::IssueAlreadyOwned)` で拒否する）。
  - (b) 複数 Issue タスクの `blocked_by_issues`・`base_priority`・`closed_issues` は、定期 GraphQL ポーリング時にタスク単位で全 `linked_issues` 分を集約して `GitHubObservation` を構築する。単一 Issue の Webhook 到着時は部分データで `linked_issues` 全体を上書きせず、対象 `task_key` の即時 GraphQL リコンシリエーションをトリガして全 Issue 集約スナップショットを投入する。
- **古い GraphQL スナップショットの無視**：`source == GraphQlPoll` かつ `fetch_started_at < task.last_webhook_observed_at` の観測は古いスナップショットとして無害に破棄し、Webhook による最新遷移の巻き戻しを防ぐ。
- **同一秒内の状態順位付け**：`github_updated_at` が同一秒で衝突した場合は進行方向の順位（`Open < InMergeQueue < Ejected < Merged`）で単調適用し、逆行イベントを無視する（脱落イベントは明示的な `Ejected` 種別として処理し、同一時刻・同一順位の `Ejected` は適用済み脱落の再送として破棄する）。比較基準は最後に適用した観測状態 `last_observed_github_state` とタスク主状態の順位の大きい方とし、直接 API（`on_merge_queue_entered`）による投入観測もウォーターマークを前進させる。現在の主状態では適用できないライフサイクル観測（`InMergeQueue` 以外への `Ejected`、投入済み・マージ済みへの `InMergeQueue`）は、メタデータ・各ウォーターマークを一切変更せずに破棄する。
- **`webhook_dedup` TTL 後の遅延再送**：SQLite の `webhook_dedup` テーブルは `storage.webhook_dedup_ttl_sec`（既定 86400 秒）で刈り込むが、TTL 経過後に遅延再送されたイベントも上記 `github_updated_at` および状態順位比較により `apply_github_observation` が冪等に吸収する。

#### 作業ツリー引き継ぎ 3 分岐と安全条件（`REQ-WS-021`〜`REQ-WS-023`）
1. **未 push 差分相当の網羅分類**：PR 未作成の worktree において、未コミット変更、未 push コミット、untracked ファイル、detached HEAD 上の作業、`git stash` の存在、およびリモートブランチとの diverged または upstream 未設定はすべて `WorktreeState::NoPrWithUnpushedLocalDiff`（黙殺・消失禁止）として分類する。
2. **`existing_worktree_handover_safe == true` の必要十分条件**：以下 4 条件をすべて満たす場合のみ `true` とし、1 つでも未充足または検査不能なら安全側（`false` → `Escalated`）へ倒す。
   - 旧ワーカーおよび当該作業ツリー内の全子プロセスの終了確認済み
   - `.git/index.lock` の不在
   - `rebase` / `merge` / `cherry-pick` / `bisect` の非進行中
   - detached HEAD でないこと
3. **4 バリアントの決定規則**：
   - `HasExistingPr { pr_number }` → 元 worktree 非接触で新規 child worktree にリモート PR ブランチをチェックアウト
   - `NoPrWithPushedBranch` → 新規 child worktree にリモート作業ブランチをチェックアウトして続行
   - `NoPrWithUnpushedLocalDiff` → `HandoverOrEscalate` かつ `existing_worktree_handover_safe == true` のみ既存 worktree 引き継ぎ、それ以外は差分保全のまま `Escalated`
   - `NoPrClean` → 既定ベースブランチから新規 child worktree を作成して開始

### 2.4 中核判定器・遷移関数のシグネチャ設計

Lean 4 証明対象の遷移関数は単一 `&mut RepoPool` 粒度で定義し、全操作を純粋関数として網羅する。

```rust
pub fn apply_github_observation(
    pool: &mut RepoPool,
    new_task_key: TaskKey,
    obs: GitHubObservation,
    retry_policy: &RetryPolicy,
    issue_close_verify_grace_sec: DurationSecs,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_entered(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    obs_time: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_merged(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    closed_issues: &[IssueNumber],
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn on_merge_queue_ejected(
    pool: &mut RepoPool,
    pr_number: PrNumber,
    reason: EjectionReason,
    retry_policy: &RetryPolicy,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_merged_issue_closures(
    pool: &mut RepoPool,
    task_key: TaskKey,
    closed_issues: &[IssueNumber],
    issue_close_verify_grace_sec: DurationSecs,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn link_pr_to_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    pr_number: PrNumber,
) -> Result<TransitionOutcome, DomainError>;

pub fn evaluate_heartbeat(
    pool: &mut RepoPool,
    worker_key: WorkerKey,
    signal: CompositeHeartbeatSignal,
    hb_policy: &HeartbeatPolicy,
    retry_policy: &RetryPolicy,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn tick_cooldown(
    pool: &mut RepoPool,
    now: TimestampSecs,
) -> TransitionOutcome;

pub fn promote_stale_prs(
    pool: &mut RepoPool,
    stale_pr_threshold_sec: DurationSecs,
    now: TimestampSecs,
) -> TransitionOutcome;

pub fn schedule_and_steal(
    pool: &mut RepoPool,
    host_budget: &GlobalHostBudget,
    global_paused: bool,
    next_epoch: &mut FencingEpoch,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_fencing(
    pool: &RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
) -> Result<(), DomainError>;

pub fn verify_fencing_and_complete(
    pool: &mut RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
    closed_issues: &[IssueNumber],
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn verify_fencing_and_update_status(
    pool: &mut RepoPool,
    task_key: TaskKey,
    reported_epoch: FencingEpoch,
    now: TimestampSecs,
) -> Result<TransitionOutcome, DomainError>;

pub fn enqueue_task(
    pool: &mut RepoPool,
    new_task_key: TaskKey,
    linked_issues: Vec<IssueNumber>,
    parent_issue: Option<IssueNumber>,
    blocked_by_issues: Vec<IssueNumber>,
    priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError>;

pub fn complete_awaiting_task_manually(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

pub fn recover_escalated_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

/// `TaskNotFound` → `InvalidStateTransition`（`Completed` / `Escalated`）の順に、状態を変える前に検査する。
pub fn escalate_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    cause: ExternalEscalationCause,
) -> Result<TransitionOutcome, DomainError>;

/// `TaskNotFound` → `InvalidStateTransition`（`Escalated` 以外）の順に、状態を変える前に検査する。
pub fn complete_escalated_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
) -> Result<TransitionOutcome, DomainError>;

/// `WellFormed(pool, next_epoch)` の 15 条件（Lean の `structure WellFormed` のフィールドと 1 対 1）を判定する。
pub fn is_well_formed(pool: &RepoPool, next_epoch: FencingEpoch) -> bool;

pub fn exclude_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    by_label: bool,
) -> Result<TransitionOutcome, DomainError>;

pub fn unexclude_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    by_label: bool,
) -> Result<TransitionOutcome, DomainError>;

pub fn reprioritize_task(
    pool: &mut RepoPool,
    task_key: TaskKey,
    priority: PriorityTier,
) -> Result<TransitionOutcome, DomainError>;

impl SchedulerState {
    /// `RepoKey` 重複 → プール間の `WorkerKey` 重複 → 有効リースの epoch → `is_well_formed` の順に検査し、
    /// 状態を変える前に拒否する。
    pub fn add_pool(&mut self, pool: RepoPool) -> Result<(), DomainError>;
    /// 未登録リポジトリ → プール間の `WorkerKey` 重複 → プール内の検査の順に検査してから登録する。
    pub fn register_worker(&mut self, target_repo: RepoKey, target_worker: WorkerKey) -> Result<(), DomainError>;
    /// 未登録リポジトリ（`RepoNotFound`）→ 稼働ワーカーの残存（`RepoHasBusyWorkers`）の順に検査し、プールを外して返す。
    pub fn remove_pool(&mut self, target_repo: RepoKey) -> Result<RepoPool, DomainError>;
    /// 全リポジトリ横断のホスト資源予算を更新する。
    pub const fn set_host_budget(&mut self, budget: GlobalHostBudget);
}

pub fn set_pool_paused(
    pool: &mut RepoPool,
    paused: bool,
) -> TransitionOutcome;

pub fn decide_worktree_handover(
    worktree_state: WorktreeState,
    policy: WorktreePolicy,
    existing_worktree_handover_safe: bool,
) -> WorktreeHandoverDecision;

pub fn check_action_authority(
    action: RequestedAction,
) -> AuthorityDecision;
```

- `verify_fencing` は完了報告・状態更新・push 入口の 3 経路で共通利用され、`active_lease == None` または `epoch` 不一致であれば必ず `Err(DomainError::StaleEpoch)` を返す（`REQ-WS-019`）。
- **`TaskKey` 重複拒否規則（ULID 方式）**：`enqueue_task` および `apply_github_observation`（`obs.task_key == None` の新規タスク作成時）は、Shell が生成した ULID 由来の `new_task_key: TaskKey` を受け取り、`pool.tasks` 内に同一 `TaskKey` が既に存在する場合は状態 `RepoPool` を一切変更せず `Err(DomainError::DuplicateTaskKey)` で拒否する（中央シーケンスカウンタなしで `WellFormed(pool, next_epoch)` 条件 1 を帰納保存する）。
- **Issue 排他性拒否規則**：`enqueue_task` および `apply_github_observation` による新規タスク登録・同期において、対象の `linked_issues` に既存の別アクティブ（`state != TaskState::Completed`）タスクが保持する `IssueNumber` と重複する要素が 1 件でも含まれる場合、状態 `RepoPool` を一切変更せず `Err(DomainError::IssueAlreadyOwned)` を返して安全に拒否する（`REQ-WS-034`）。
- **PR 一意性拒否規則**：`link_pr_to_task` および `apply_github_observation` による PR 紐付けにおいて、指定された `PrNumber` が既存の別アクティブ（`state != TaskState::Completed`）タスクの `pr_number` と重複する場合、状態 `RepoPool` を一切変更せず `Err(DomainError::PrAlreadyLinked)` を返して安全に拒否する（`REQ-WS-034`）。
- **`enqueue_task` の初期依存取得と `pr_merged_at` 時刻基準**：`worksteal-runtime` は `enqueue_task` 呼び出し前に GitHub から対象 `linked_issues` の初期 `blocked_by_issues` を取得して渡す（取得不能時は安全側で投入を拒否するか、初回同期完了まで `Blocked` とする）。また `pr_merged_at` にはローカル `Clock` 基準の観測時刻 `now` を記録し、猶予経過判定は `now >= pr_merged_at.saturating_add(issue_close_verify_grace_sec)` で行う。
- **Aeneas 適合集合ヘルパ分離**：`normalize_issue_list`（挿入ソート＋隣接重複除去）、`has_common_issue`（2 ポインタ走査）、`filter_internal_blockers`、`all_issues_closed` は不変スライス上の明示的インデックス `while` ループで実装し、`pool.tasks.push(...)` より前の読み取り専用フェーズで `DuplicateTaskKey`・`IssueAlreadyOwned`・`PrAlreadyLinked` の全排他性検査を完了させる。
- `set_pool_paused` および `SchedulerState::set_global_paused` は即時 `pause`/`resume` を純粋状態へ反映する（`REQ-WS-003`）。`SchedulerState::set_host_budget` はホスト資源予算の観測値を反映する（`REQ-WS-007`）。
- **`escalate_task` の受理範囲**：`Completed`・`Escalated` 以外の全状態を受け付ける（Quint の `requestRestrictedAction` のガードと同じ）。有効リースがあれば外して担当スロットを `Idle` へ戻し、旧ワーカーへ `InterruptWorker` を出す（`REQ-WS-025` の「一切実行しない」）。`NotifyLieutenant` は常に出す（`REQ-WS-026`）。
- **`SchedulerState::remove_pool`**：`Busy`（稼働中 `Draining` を含む）ワーカーが残るリポジトリの削除を `Err(DomainError::RepoHasBusyWorkers)` で拒否する（config-schema §3.2）。`WellFormed` により、稼働スロットがなければ `Assigned` のタスクもない。
- **`WorkerKey` のプール間一意性**：`SchedulerState::add_pool` は、取り込むプールのワーカーが既存のプールに登録済みなら `Err(DomainError::DuplicateWorkerKey)` で拒否する（検査順は `DuplicateRepoKey` → `DuplicateWorkerKey` → `StaleEpoch` → `PoolNotWellFormed`）。取り込むプールが `WellFormed` を満たさなければ `is_well_formed` の判定で `Err(DomainError::PoolNotWellFormed)` を返す。永続化からの復元（hydrate）は、永続化済みの `next_epoch` で `SchedulerState::new` を作り、プールごとに `add_pool` を呼ぶ経路だけで行う。`SchedulerState::register_worker` は、未登録の `RepoKey` を `Err(DomainError::RepoNotFound)`、いずれかのプールに登録済みの `WorkerKey` を `Err(DomainError::DuplicateWorkerKey)` で拒否してから、`RepoPool::register_worker`（容量と自プール内の重複を検査）へ委ねる。Shell は `SchedulerState` が管理するプールへのワーカー登録をこの関数で行い、`RepoPool::register_worker` を直接呼ばない（定理 2 の越境割当なし、`REQ-WS-005`・`REQ-WS-006`）。Quint 仕様ではワーカーの所属リポジトリが `workerRepo` で固定され、プール間の重複が構成上起きないため、`SchedulerState::register_worker` に対応する action は置かない。

---

## 3. 形式検証および Lean 4 定理証明設計

### 3.1 帰納不変条件 `WellFormed` と Lean 4 証明対象 7 定理

`worksteal-domain` から Charon / Aeneas で抽出した Lean 4 関数に対し、まず構造的整合条件 `WellFormed(pool, next_epoch)` を定義し、初期状態で成立かつ全遷移関数が `WellFormed` を保存することを帰納証明の土台に据える（`REQ-WS-027`）。`next_epoch` は `SchedulerState` 側の値であるため、述語は `RepoPool` と `next_epoch` の 2 引数とする（Lean 定義：`verification/lean-aeneas/WorkstealDomainProofs/Invariant/WellFormed.lean`）。

#### `WellFormed(pool, next_epoch)` の構成条件
1. `pool.tasks` 内の全 `TaskKey` は互いに重複しない（新規タスク生成関数 `enqueue_task`・`apply_github_observation` が先頭の読み取り専用フェーズで `DuplicateTaskKey` を拒否するため、中央採番カウンタなしで帰納的に保存される）、`pool.slots` 内の `WorkerKey` は重複しない。
2. `pool.slots.len() <= pool.max_workers`。
3. 任意のタスク `t` について、`t.state == TaskState::Assigned` であることと `t.active_lease.is_some()` であることは同値である。
4. `Task.active_lease` と `WorkerSlot.current_task` は全単射である（あるタスク `t` が `active_lease = Some(l)` を持つことと、`l.worker_key` のスロットが稼働中（`Busy` または一時停止中の `Draining`）かつ `current_task == Some(t.key)` であることは同値。稼働中スロットは必ず担当タスクを持つ）。
5. すべての有効な `Lease.epoch` は互いに異なり、`next_epoch` より厳密に小さい。
6. 任意のタスク `t` について、`t.linked_issues` と `t.blocked_by_issues` は重複なし昇順であり、`t.blocked_by_issues` は `t.linked_issues` と交わらない（同一タスク内包含の自己依存なし）。`linked_issues` を観測で置き換えるときは、主状態に関わらず取り込まれた依存を `blocked_by_issues` から除く。
   - 追加条件：`Assigned` のタスクは `blocked_by_issues` が空である（定理 `blocked_task_never_assigned` を状態の性質として直接読める）。
7. **Issue 排他性**：任意の 2 つの異なるアクティブ（`state != TaskState::Completed`）タスク `t1 != t2` 間で、`t1.linked_issues` と `t2.linked_issues` は交わらない（共通の `IssueNumber` を持たない）。
8. **PR 一意性**：任意の 2 つの異なるアクティブ（`state != TaskState::Completed`）タスク `t1 != t2` 間で、`t1.pr_number == Some(p)` かつ `t2.pr_number == Some(p)` となる重複が存在しない（1 タスク 0..1 PR）。

#### 証明対象 7 定理

| 定理名 | 数学的主張（`WellFormed(pool, next_epoch)` 前提） | 対応要求 |
| --- | --- | --- |
| `no_double_assignment` | 任意の到達可能状態において、同一の `TaskKey` を `current_task` または有効な `Lease` として保持する `Busy` ワーカーは高々 1 つである（二重割当 0）。 | `REQ-WS-014` |
| `repo_worker_cap_preserved` | 任意の `RepoPool` において、`Busy` 状態のワーカー数は常に `pool.max_workers` 以下であり、他リポジトリのワーカーが越境割当されない（`reload` 時も `new_max_workers < current_busy_count` を拒否するため常時成立）。越境割当なしは、単一 `RepoPool` の遷移が自プールのスロットにしか割り当てないことに加え、`SchedulerState` 層でプールをまたぐ `WorkerKey` の一意性（`add_pool`・`SchedulerState::register_worker` の `DuplicateWorkerKey` 拒否）で成り立つ（Lean 名 `no_cross_repo_assignment_reachable`）。 | `REQ-WS-005`, `REQ-WS-006` |
| `stale_epoch_rejected` | `task.active_lease != Some(l) || l.epoch != reported_epoch` である任意の完了報告・状態更新・push 検証（`verify_fencing*`）は必ず `Err(DomainError::StaleEpoch)` を返し、状態 `RepoPool` を一切変更しない。 | `REQ-WS-018`, `REQ-WS-019` |
| `blocked_task_never_assigned` | `task.blocked_by_issues` に未解決の外部 `blocked by` 依存 Issue（GitHub 上で未 `CLOSED` かつ `task.linked_issues` 外）が 1 件以上存在する限り、当該タスクは `Assigned` 状態へ遷移しない。 | `REQ-WS-008`, `REQ-WS-035` |
| `poison_pill_escalated` | `task.retry.attempts.saturating_add(1) >= retry_policy.limit` に到達した失敗遷移の後、当該タスクの状態は必ず `TaskState::Escalated` となり `NotifyLieutenant` 副作用が生成される。 | `REQ-WS-024` |
| `issue_disjointness_preserved` | 任意の到達可能状態において、異なる 2 つのアクティブ（`state != TaskState::Completed`）タスク `t1 != t2` の `t1.linked_issues` と `t2.linked_issues` は共通の `IssueNumber` を持たず、衝突する登録・`enqueue_task`・同期は必ず `Err(DomainError::IssueAlreadyOwned)` を返して状態を変更しない。 | `REQ-WS-034` |
| `pr_uniqueness_preserved` | 任意の到達可能状態において、異なる 2 つのアクティブ（`state != TaskState::Completed`）タスク `t1 != t2` が同一の `PrNumber` を保持することはなく、衝突する PR 紐付け・同期は必ず `Err(DomainError::PrAlreadyLinked)` を返して状態を変更しない。 | `REQ-WS-034` |

#### 証明した主張の形と分担（段 2c-2：#21 / 段 2c-3：#22 / 段 2 追補：#26）

- **保存と拒否で正当性の強さが異なる。** 遷移による `WellFormed` の保存は「遷移が `ok` で返ったならば」の部分正当性で示す。遷移は `global_queue`・`local_deque`・タスク列へ `Vec.push` し、その長さの上界は `WellFormed` の外にあるためである。拒否（`stale_epoch_rejected`、`IssueAlreadyOwned`・`PrAlreadyLinked` の拒否）は全正当性で示し、「必ず `Err` を返し、プールを変更しない」までを主張する。拒否はプールへの `push` より前に決まり、途中の `Task::new`・正規化は失敗しないためである。
- **既存タスクへの観測の無視 3 分岐。** `apply_github_observation` で既存タスクへの観測が古い（`is_stale_observation`）、対象タスクが `Completed`、観測の状態が適用できない（`is_lifecycle_inapplicable`。`Escalated` への `InMergeQueue`・`Merged` を含む）のいずれかなら、`Err` ではなく `Ok(ObservationIgnored)` を返してプールを変更しない。既存タスクへの観測の拒否定理は、この無視（Lean 名 `IgnoredOutcome`）を結論に含む。
- **観測での検査の優先順位。** 観測（新規作成・既存タスク）では、Issue 衝突の検査が PR 衝突の検査より先に走る。PR が衝突する観測の拒否定理は「`Err(IssueAlreadyOwned)` または `Err(PrAlreadyLinked)`」の選言を結論とし、Issue 衝突がないと仮定すると、新規作成では必ず `Err(PrAlreadyLinked)` を返し、既存タスクでは `Err(PrAlreadyLinked)` か、古い観測・`Completed`・適用不能のときの `Ok(ObservationIgnored)` を返す（`pr_uniqueness_rejects_observation_new_exact` / `_existing_exact`）。`link_pr_to_task` は常に `Err(PrAlreadyLinked)` で拒否する。
- **#21 と #22 の分担。** #21 は、公開 27 遷移のうち複合 3 遷移を除く 24 遷移での `WellFormed` 保存（`wellFormed_basicStep`）、定理 6 の 24 遷移での保存と拒否側（投入・観測）、定理 4 の遷移形と割当経路、定理 7 の保存・受理側・拒否側（紐付け・観測）を証明した。#22 は、複合 3 遷移（`apply_github_observation`・`schedule_and_steal`・`evaluate_heartbeat`）での保存、公開 27 遷移の成功ステップ `Step` と到達可能性 `Reachable` による「任意の到達可能状態」の主張（`reachable_wellFormed` と定理 1・2 (i)・4・6・7 の `*_reachable`）、定理 2 (ii) の越境割当なし（`SchedulerState` 層）、定理 5 のハートビート経路と公開入口を証明した。
- **#26（段 2 追補）。** 公開遷移に `escalate_task`・`complete_escalated_task` を加え（公開 29 遷移＝基本 26 遷移＋複合 3 遷移）、`Escalated` を GitHub 観測で動かさない変更（`escalated_preserved_by_observation`）、`SchedulerState` 層の `set_host_budget`・`remove_pool`、`add_pool` の `is_well_formed` 検査（`is_well_formed_sound`・`add_pool_rejects_ill_formed`）を証明した。`escalate_task` は拒否 2 本と受理（`restricted_action_escalated`：`Escalated`・リースなし・`next_retry_at = None`・`attempts` 不変・担当スロットの `Idle` 化・`NotifyLieutenant` の生成）を、`complete_escalated_task` は拒否 2 本と受理（`complete_escalated_task_accepts`）を全正当性で示した。`apply_github_observation` は任意の観測の後も `Escalated`・リースなしを保ち（`escalated_preserved_by_observation`、部分正当性。メタデータと依存の同期は適用する）、直接入口 2 本は `Ok(ObservationIgnored)`・プール不変を全正当性で示した（`escalated_ignores_merge_queue_entered`・`escalated_ignores_merge_queue_merged`）。`is_well_formed` は健全性だけを証明し、完全性は Rust の試験で裏付ける。
- **到達可能性の前提。** `Reachable` は、`RepoPool::new` から公開 29 遷移の成功ステップだけで到達できる状態である。Shell が 29 遷移以外で `RepoPool` のフィールド（Rust 上すべて `pub`）を直接書き換えないことを前提とする（強制は段 3 の境界検査で扱う）。`next_epoch` は全プールで共有されるため、ほかのプールの割当で `next_epoch` が進むこと（`bump`）も到達可能性に含め、`WellFormed` が `next_epoch` の増加で保たれることを示した（`wellFormed_mono_epoch`）。`SchedulerState` 層の到達可能性 `SchedReachable` は、`add_pool`・`set_global_paused`・`set_host_budget`・`register_worker`・`remove_pool` と、プール単位の遷移の持ち上げからなる。`add_pool` は取り込むプールを `is_well_formed` で検査し、`true` を返したならば `WellFormed` であること（`is_well_formed_sound`）から、取り込んだプールの `WellFormed` を前提に置かずに導く。永続化からの復元（hydrate）は「永続化済みの `next_epoch` で `SchedulerState::new` → プールごとに `add_pool`」とするため、復元した状態は `SchedReachable` に入り、プール単位の `Reachable` の基底を変える必要はない。持ち上げる遷移は、公開 29 遷移から `RepoPool::register_worker` だけを関数の同一性で除いた 28 遷移（`PoolStep`）であり、28 遷移が新しい `WorkerKey` を持ち込まずリポジトリキーを変えないことは `poolStep_noNewWorkers`・`poolStep_keys` で機械証明した。`SchedulerWellFormed` は、各プールの `WellFormed`、プール間のワーカーキーの素性、`RepoKey` の一意性からなる。
- **定理 5 の形。** Merge Queue 脱落の失敗遷移 `apply_ejection_to_task` と公開入口 `on_merge_queue_ejected` は全正当性で示した。ハートビート側の失敗遷移 `fault_worker_and_release` は上限判定の前に deque を `global_queue` へ移す（`push`）ため、全正当性は `global_queue` と担当スロットの deque の長さの和が `Usize.max` 未満という容量仮定の下で示し、仮定なしでは「`ok` で返ったならば」の部分正当性で示した。公開入口 `evaluate_heartbeat`（担当タスクのリースが失効した場合）と `apply_github_observation`（既存の `InMergeQueue` のタスクへの `Ejected` 観測で、タスクが `InMergeQueue` を離れた場合）も部分正当性で示した。いずれも上限に達していれば `Escalated` となり、`NotifyLieutenant` が生成される。

### 3.2 CI ゼロゲート（Lean 4 / Aeneas）

CI では以下の 5 指標すべてが **0** であることを必須ゲートとする。対象は `worksteal-domain` と `tools/syn-check/judge` の両方である（`verification/lean-aeneas/scripts/verify.sh`、CI ジョブ `Lean Verify Gate`）。

1. **生成物ドリフト = 0**：`worksteal-domain` と `tools/syn-check/judge` を Charon → Aeneas で再抽出した結果とコミット済み Lean ファイルの差分が 0。
2. **`lake build` 警告 = 0**：全ライブラリでビルド警告をエラー扱いとし、警告 0 で通過。
3. **推移的な未解釈公理参照 = 0**：証明ディレクトリ配下の全ファイルが監査対象に import されていることを確かめたうえで、抽出モデル（モジュールごとに起点数の下限あり）の `.Insts.` 以外の全定義から依存を推移的にたどり、Aeneas が生成した `axiom`（`Option::eq` / `Option::clone` / `Debug` 等）を含む標準 3 公理以外へ到達しない（`AxiomAudit.lean`）。
4. **`sorry` = 0**：手書き証明ファイル群に `sorry` / `admit` および信頼を逃がす構文（`native_decide`、修飾子付きを含む `axiom` / `opaque` 宣言、`set_option linter.* false` 等）が 0 件。
5. **公理監査 = 標準 3 公理のみ**：証明モジュールで定義された全定数（`private` を含み、名前による除外なし）の依存公理が `{propext, Classical.choice, Quot.sound}` の部分集合であり、必須定理がすべて存在し、`Lean.collectAxioms`（`#print axioms` と同じ走査）でも同じ結果になること（手書きの `#print axioms` 一覧ではなく定義モジュール単位で全体を走査する）。

### 3.3 clean-room Quint 仕様汚染防止と Veil / Aeneas 環境分離

- **仕様汚染防止（clean-room 原則）**：段 1 で記述する `verification/quint/*.qnt` は [docs/spec/srs.md](../spec/srs.md) および `features/*.feature` のみから記述し、Rust 実装のコードを写し取らない（`REQ-WS-028`）。
- **ツールチェイン完全分離**：仕様側（Veil → Lean）と実装側（Charon / Aeneas → Lean）は要求する Lean バージョンが異なるため、以下のようにディレクトリ・`lean-toolchain`・CI ジョブを完全分離する。

```text
verification/
  quint/                 # Quint 仕様 (.qnt)、ミュータント、Gherkin 対応 quint test
  lean-veil/             # 仕様側 Lean（Veil 専用 lean-toolchain・lakefile）
  lean-aeneas/           # 実装側 Lean（Aeneas 専用 lean-toolchain・lakefile・7 定理証明）
```

---

## 4. Imperative Shell（`worksteal-runtime` / `worksteal-cli` / `worksteal-lint`）設計

### 4.1 単一イベントループ・ポートトレイト・外部境界アダプタ

`worksteal-runtime` は単一ライター原則に基づき、すべての入力（ローカル Webhook、定期 GraphQL ポーリング、ハートビートタイマー、CLI コマンド、`SIGHUP` 設定再読込）を 1 本の有界チャネル経由で単一イベントループへ集約する。

また、ITF 1:1 MBT リプレイを決定論的に実行するため、外部境界はすべて `worksteal-runtime` 内のポートトレイト（`src/ports/`）として抽象化し、本番では実アダプタ（`src/adapters/`）、試験・MBT 時は決定論的モック（`src/fakes/`）を注入する。6 ポートは同じ失敗型 `PortError`（`Unavailable`・`RateLimited` は再試行、`Malformed`・`Rejected` は再試行しない）を返す。

| ポートトレイト | 本番アダプタ | 責務と境界防御 |
| --- | --- | --- |
| `ClockPort` | `SystemClock` | 現在 UNIX 秒（`TimestampSecs`）の供給。核は時計を持たず、ドライバが読んだ時刻を入力の値として渡す（後退は核が受け取った最大の値で抑える。同じ核ならドライバを作り直しても続く）。MBT 時は手動進行する `FakeClock` を注入。 |
| `GitHubPort` | `GitHubGraphQlAdapter` | リポジトリ単位のスナップショット（`RepoSnapshot`）と 1 タスク分の即時リコンシリエーション（`TaskSnapshot`）の取得。生 JSON を境界で DTO へ型変換し（PBT 対象）、DTO から `GitHubObservation` への写像は核の純関数（`runtime_core/observation_mapping.rs`）が行う（PR は先に持ち主のタスクを PR 番号か閉じる Issue で引き、持ち主がいればタスクの紐付く Issue 全体に閉じる Issue を足した集合を、いなければ閉じる Issue の集合を 1 タスクとして観測する。閉じた Issue と依存はその集合の Issue のスナップショットから集め、スナップショットにない Issue があればタスクの今の依存を残す。既存タスクの Issue は紐付く Issue 全体を 1 つの観測にまとめ、PR を持つタスクでは PR の番号を載せず順序の時刻も進めない。どのタスクにも属さない未クローズの Issue は 1 Issue＝1 タスクにする。除外ラベルの Issue からはタスクを作らず、既存タスクの除外ラベルはスナップショットに揃える）。 |
| （受信専用） | `LocalWebhookServer` | `127.0.0.1` 限定で既存 Orca GitHub イベント連携からの転送を受信し、共有シークレット HMAC 検証・最大ボディサイズ超過即拒否の後、`WebhookDelivery { delivery_id_hash, received_at, event }` を入力として送る。`WebhookEvent` は `MergeQueue`（Merge Queue の遷移を直接適用）・`Reconcile`（部分データなので対象タスクを取り直す）・`Ignored`（処理済みの記録だけ）の 3 種（N1）。 |
| `OrcaPort` | `OrcaCliAdapter` | `claude-start-gate` の起動前判定（`check_start_gate`）と起動の記録（`record_start`）、ワーカーの起動（未送信初回は PR #71 の `start_authorized` で直接送信し、送信開始後・旧 Run 照合では `task-list` と `worker-list --full` で印が一意に特定できた場合のみ `Found`、不在・未読頁は `Unconfirmed` として自動再起動せず保留＋原因別 1 回通知）、状態取得（語彙外は `OrcaStatusSample::Unknown`）、停止（`stop_unknown` 時は `worker-stop` を自動再送せず `worker-abandon` への自動代替も行わず、`worker-show` 監視＋担当 Orca Bot へ 1 回通知）。運用者による 1 件指定の明示未起動確認は `worksteal confirm-not-started`（`--dry-run` 副作用 0・監査ログ記録・冪等）で行う。シェル非経由 `Command::new`、タイムアウト厳守。 |
| `GitWorktreePort` | `GitWorktreeAdapter` | D3 の作業ツリー検査（`inspect_worktree`。`unpushed_safe` は安全条件のうちアダプタが判定できる分だけで、旧ワーカーの終了は核が合成する。N13。`NoPrWithPushedBranch` のときは push 済みリモート作業ブランチの実名を `pushed_branch` に返し、核はその名前で子作業ツリーを作る。名前がなければ引き継がずにエスカレーションする）、子作業ツリーの作成（`prepare_child_worktree`、冪等）、`pre-push` 防護の設置（`install_push_guard`、旧 `epoch` の push 入口を遮断）。`git push --force` 禁止、検査不能時は安全側（`Escalated`）。 |
| `HostBudgetPort` | `HostBudgetMonitor` | macOS `sysctl kern.num_files`、`heavy-queue status`、Lean / Apalache プロセス数観測と、作業ツリー内のプロセス・`heavy-queue` の札の有無（複合ハートビート用）。読み取り専用、取得失敗時は安全側（割当を止める上限値の予算）。 |
| `LieutenantNotifierPort` | `LieutenantNotifier` | 担当の Orca Bot（`escalation.target_bot`）への連絡（`Escalated`・`Handover`・`ReloadFailed`・`DeliveryAbandoned`・`SnapshotUnavailable`）。本文に冪等キーを含め、受け手が重複を除けるようにする。引き継ぎ通知は同じリポジトリ・タスク・世代の起動成功を永続化するまで保留し、未起動で終了すれば送信は 0 回、通常完了すれば 1 回となる。送信後、配送完了の永続化前にクラッシュすると、再起動時に同じキーで再送する。`UnpushedDiffUnsafe` の `Escalated` は、元の作業ツリーのパスを核が呼び出し元から明示的に受け取る（割当前の判定は旧担当の `DispatchRecord.worktree`、起動配送時の再検査の拒否は起動命令の `Existing` のパス。描画時の `dispatches` は新しい担当の予約行に置き換わりうるので引かない）。パスは生成時の `escalation.target_bot` と `escalation.channel` を添えた `WorktreeDisclosure` として `payload_json` に保存し、`orca-mail` の本文にだけ `worktree_path: <JSON 文字列>` の 1 行で書く（改行・空白は JSON でエスケープし、UTF-8 でないパスは `WorktreePath::to_stored` の `bytes:` 形式）。パスが不明なら `worktree_path: null`。`stdout` の経路・件名・引数・ログ・メトリクス・`DeliveryAbandoned` には書かない。核は初回・再送とも配送の前に、保存した `target_bot` が送信できる名前で、そのリポジトリの現行の `target_bot`・`channel` が保存した値と一致することを確かめる。違う・リポジトリが無い・名前が無効なときは、行を `pending`・`failed_retry` のまま試行を消費せずに保留する（設定が戻れば 1 回だけ送る。無効な名前は補正しない）。開示付き通知は失敗の種類によらず打ち切らない（`fail_delivery`）。`RetrySchedule::after_failure` が `DeadLetter` を返す失敗、つまり `Rejected`（Orca の `ok:false`）・`Malformed`（`ok` を欠く `bot_not_found` などの応答）と、上限（10 回）に達した一時エラーは、試行を戻して `RetrySchedule::MAX_BACKOFF_SECS`（300 秒）後に同じ行を送り直す（`last_error_code` は `DisclosureHeld`）。上限までの一時エラー（`Unavailable` など）は従来どおりバックオフで試行を消費する。開示のない通知の上限と打ち切りは変えない。保留中の行は `failed_retry` のまま残り、専用のログ・メトリクスはない（宛先・経路の照合で止めた行は `last_error_code` も変えない）。無効な名前を保存した行と、宛先を受け付けない Orca Bot への行は、運用者が直すまで保留が続く。アダプタも保存した経路でだけ送り、登録が違えば送らずに失敗する（`orca-mail` への既定の振替をしない）。宛先の名前の規則（1〜64 文字、`-` で始まらない、空白・制御文字なし）は `EscalationSettings::is_addressable_bot` 1 か所にあり、設定の検証と送信の両方が使う。秘密情報・トークン非含有。 |
| （公開専用） | `PrometheusMetricsServer` | 設定された `metrics.bind_addr`（既定 `127.0.0.1`、LAN・VPN 内明示 IP や `0.0.0.0` を含む任意の有効 IP アドレス指定可）で `GET /metrics` を公開。読み取り専用、機密値非含有。 |

#### sans-I/O の核 `RuntimeCore<S: CommitSink>`

- 核（`src/runtime_core.rs`）はポートを 1 つも持たず、`handle(&mut self, RuntimeEnvelope { now, input }) -> RuntimeOutputs { requests, replies, fatal }` だけを公開する。外部呼び出しは `PortRequest`（`Deliver`・`RecordStart`・`CheckStartGate`・`InspectWorktree`・`FetchTaskSnapshot`・`ReadConfig`）として出し、ドライバが実行して結果を入力として戻す。ドメインの遷移はすべて `CoreGateway` を通す（`WS-LINT-010`）。
- 入力は送り手ごとの群に分ける：`Timer`（`CooldownSweep`・`StalePrSweep`・`IssueCloseSweep`・`ScheduleRound`・`OutboxDue`）、`Observation`（`RepoSnapshotFetched`・`TaskSnapshotFetched`・`WebhookReceived`・`FetchFailed`）、`Heartbeat`（`WorkerSampled`・`HostSampled`）、`Gate`（`StartGateChecked`・`WorktreeInspected`）、`Delivery`、`Control`（`TaskControl`・`PoolControl`・`ReportControl`）、`Config`（`ReloadRequested`・`ConfigRead`・`ConfigReadFailed`）、`Restarted`。処理は `*_step.rs` の `impl` に分ける。
- 1 ステップは `CoreGateway::prepare`（または `prepare_batch`）→ 効果を配送内容つきの Outbox 行へ描画 → `CommitSink::persist`（ドメインの差分と Shell 側の行の束 `CommitBatch` を 1 トランザクション）→ `CoreGateway::commit` の順に進める。拒否は監査行だけを `CommitSink::persist_side` で小さなトランザクションに書き、応答に載せる。確定の失敗だけは `fatal` を返し、ドライバは核を捨てて DB から復元する。`SyncDriver` は 1 回の `drive` の入力の上限（既定 `MAX_STEPS`）に達して処理していない入力が残れば、捨てずに `FatalError::StepLimitExceeded` を返す。
- **外部判定の 2 相処理**：`orca.start_gate_command` があり `allowed_agents` に `claude` を含むプールでは、`ScheduleRound` が世代の発行の前に `CheckStartGate { repo, seq }` を出し、`StartGateChecked { repo, seq, verdict }` が許可のときだけ同じ入力の中で 1 本割当（`ScheduleOne`）を 1 回行う（`tick_interval_sec` を過ぎた判定と、通し番号 `seq` が今の問い合わせと違う遅れた判定は捨てる。`tick_interval_sec` を過ぎた問い合わせと、ゲート対象でなくなった・設定から外れたプールの問い合わせは、巡の頭と再読込の確定後に全プールまとめて捨てる。一時停止中のプールは問い合わせない）。`claude-start-gate` の間隔は全体で数えるので、どこかのプールで問い合わせ中か、`record_start` を伴う起動命令が未完了（`Pending`・`InFlight`・`FailedRetry`）で残っている間は問い合わせない（ゲート対象のプール横断で、起動の記録が済むまで 1 本ずつ。REV37-001）。それ以外のプールは `Idle` スロットの順に 1 本割当を繰り返す（`schedule_and_steal` と同じ順序）。ゲート対象の引き継ぎで割当直前の再検査を要求した場合、その時点の許可は使い切る。再検査後は同じ全プール共通のゲートで許可を取り直し、再検査の鮮度・対象タスク・旧担当・割当先を照合してから確定する。問い合わせ枠を取れない場合や判定が期限切れの場合は、次の巡回で候補と作業ツリーを調べ直す。前の担当（`worker_dispatches` の旧世代の行）があるタスクの再割当は、`InspectWorktree` の結果が来るまで確定せず、`existing_worktree_handover_safe = inspection.unpushed_safe ∧ 旧ワーカーの、旧担当の世代で採った直近の Orca 状態が終了（Completed・Errored）` で `decide_worktree_handover` を適用する（標本は世代と組で持つ。世代はワーカーが今リースを持つならその世代、なければそのワーカーが最後に配送へ出した世代。別の世代の標本・`Unknown`・標本なしは `false`。REV37-006）。初回検査と割当直前の再検査にはそれぞれ固有の通し番号を付け、リポジトリ・タスク・作業ツリーとともに応答で照合する。結果は要求時の旧担当にだけ適用する。同期ドライバは外部処理の完了後に時計を読み、その時刻で核が検査とゲート許可の期限を判定する。検査の要求は要求した時刻、成功結果は `inspected_at` を持ち、`2 * tick_interval_sec` を過ぎたら捨てて検査し直す（REV37-007。巡回の間隔が `tick_interval_sec` を少し超えても、前の巡の結果を次の巡で消費できる。RR37-001）。現行要求への検査失敗は、要求時と同じ旧担当のタスクが `Queued` なら、プールの一時停止中も受信時に昇格する。検査の要求は `WorktreeInspectionRequested` の監査行に残す。`EscalatePreservingDiff`・検査失敗・旧作業ツリー不明は `escalate_task(UnpushedDiffUnsafe)` にして世代を進めない（D3・N13）。確定と同じトランザクションで、旧世代の `Interrupt` と担当 Orca Bot への `Handover` 通知を積む（Q13）。
- **観測**：`MergeQueue` の Webhook は、PR を持つタスクへの `GitHubObservation`（`source = Webhook`、紐付く Issue と依存はタスクの値）として `apply_github_observation` で適用する。順序はペイロードの `at`（`github_updated_at`）、受信の障壁 `last_webhook_observed_at` と冷却・猶予の起点はループの `now` にする。PR を持つタスクがなければ `TaskNotFound` で拒否・監査する。設定にないリポジトリの Webhook（`MergeQueue`・`Reconcile`）は GitHub を呼ばず、処理済みの記録と `WebhookUnknownRepo` の監査行を 1 つの小さなトランザクションで書いて捨てる（REV30-008）。`FetchFailed { repo, task, error }` はタスクの取り直しなら対象タスクを持つ。同じタスクの取り直しが `Malformed` で 3 回続いたら（`TaskSnapshotFetched` の成功で数え直す）、PR が紐付いたマージ前のタスクは PR だけの `TaskSnapshotRequest { issues: [], pr: Some(..) }` を 1 回出してマージを確かめ、それ以外（閉じ確認待ちを含む）とフォールバックも失敗したタスクは担当 Orca Bot へ `SnapshotUnavailable` を 1 通知らせる（キー `snapshot-unavailable:{repo_id}:{task_ulid}`）。上限に達したタスクは `IssueCloseSweep` の取り直しから外す（手動の完了は Q16。REV30-002）。数はメモリにだけ持ち、再起動で数え直しても通知はキーで 1 通にまとまる。
- **制御入力**：報告の世代は生の `u64` で受け、`0`・旧世代・未知のタスクは `StaleEpoch` として拒否・監査・計数する（`i64` に入らない世代は監査の `epoch` 列を空にし、要約に文字列で残す）。`CompleteTask` は `AwaitingIssueClose` なら `complete_awaiting_task_manually`（Q16）、`Escalated` なら `complete_escalated_task` を呼ぶ。`RequestRestricted` は `check_action_authority` が禁止操作なら `escalate_task(RestrictedAction)` にする。`OrcaStatusSample::Unknown` では `evaluate_heartbeat` を呼ばない。`PoolControl::ScheduleWorker` の準備が拒否されたら `Rejected` を返す（REV37-010）。
- **Outbox 配送状態機械**（`src/outbox/`）：`Pending` → `InFlight { attempt }` → `Delivered`、再試行可能な失敗は `FailedRetry { attempt, next_at }`（`min(5·2^(attempt-1), 300)` 秒、`RateLimited` は 60 秒以上）、10 回目の失敗か再試行しない失敗は `DeadLetter`（`Notice` 以外の行なら `DeliveryAbandoned` の通知を 1 通積む。`Notice` の死は連鎖させない）。未起動と確定した起動命令は 4.5 節の認可を通し、失効した割当を `Superseded` にする。送信開始の可能性がある行は再起動後も照合へ進み、照合・記録の義務は配送行の試行上限や終端状態を越えて保持する。停止・通知は配送中の停止から同じ命令を再配送し、宛先の扱いは 4.6 節に従う。
- 既存ツリーの配送時再検査が引き継ぎを拒否したら、起動と引き継ぎ通知を取り消す。配送中のクラッシュ後も、元の Run の完全な一覧で起動印の不在を確認し、Git の再検査が拒否した場合は、空の予約を履歴に残して次の引き継ぎ元から除く。印を照合できない間は再試行し、dispatch が見つかればその起動を記録する。運用者が復帰させると、通常の割当が旧ツリーを再検査し、現在の差分と旧担当の終了状態に応じて既存ツリーの継続、子ツリーの新規作成、再エスカレーションを選ぶ。
  - 同時に期限を迎えた新規起動は、確定順に 1 件ずつ `InFlight` にして配送する。先の結果を永続化した入力で残りの配送条件を再評価する。起動応答を失った場合は全プールを保留し、照合で dispatch を得てもゲート記録完了まで後続は元の状態・試行回数を保つ。正常な worker-start 応答に含まれた dispatch と `GateRecordPendingDirect` を同じトランザクションで保存した場合だけ、別タスクの非ゲート配送を許す。照合で見つかった dispatch は `GateRecordPendingLocated` とともに保存し、取得元不明の行と同じく全体を保留する。中断や通知の配送は継続する。
  - 起動前の照合を停止で中断した場合は、予約した配送回数を戻す。起動送信後に結果を確定できない場合は、その作業ツリーと `OrcaStartUnconfirmed` を SQLite に残す。再起動後は印を読み、新しい起動より先に dispatch と必要なゲート記録を確定する。照合の失敗や空一覧では試行上限にかかわらず同じ配送を保持し、起動回数を増やさず再照合を予約する。起動前の停止と同時に旧担当を特定した場合は dispatch と作業ツリーを保存し、ゲート記録の成否と一緒に未使用の試行予約を一度だけ戻す。
  - Run 受け入れ時に旧担当の終了を確認したゲート記録は、その配送行に `OrcaRunExited` を残す。正常応答の証拠がある場合は `OrcaRunExitedDirect` で保存する。記録が完了するまで、別の Run への受け入れでもこの照合結果を引き継ぐ。
- dispatch 未記録の旧担当への停止指示は、元の Run で起動キーを照合する。Run 切替時に未解決の停止指示と dispatch 未記録の起動履歴へ照合先を保存し、後の切替でもその Run を使う。照合先の dispatch の停止・終了を確認できなければ、その ID と再試行を保存し、監査に残す。対象リポジトリの通知先が設定されていれば、同じ確定で `StopUnconfirmed` 通知を 1 件積む。再起動後も同じ dispatch を停止する。
- **`Launch` の配送**（`SyncDriver`、REV36-011）：`WorktreeAssignment::NewChild` なら `prepare_child_worktree` → `install_push_guard` →（作った作業ツリーを既存として）`start_worker` →（ゲート対象なら）`record_start` の順に 1 つの配送として実行する。どこかで失敗したら配送全体を失敗として返す（各段は冪等）。起動した後に `record_start` だけが失敗したら `LaunchedUnrecorded { receipt, worktree, error }` を返し、核は dispatch と作業ツリーを `worker_dispatches` に記録し（後の中断が届く）、`GateRecordStartFailed` の監査行を残して行を失敗として再試行する。再試行では、その世代の dispatch を記録済みの命令は起動し直さず、リースが外れていても `RecordStart { key, repo }` で記録だけを出し直す（行が未完了の間はゲートを問わない。REV37-008）。
- **`--dry-run`**（SC-026）：`build_dry_run(HydrationInput, ShellRecords, ValidatedConfig) -> RuntimeCore<DryRunSink>` はポートを引数に取らない。入力は `ReadOnlySnapshot::load`（ドメインの行と Shell 側の行を 1 つの読み取りトランザクションで読む。`SQLITE_OPEN_READ_ONLY` で開いて読み、すぐ閉じる。本体と `-wal` に 1 バイトも書かない。`-shm` は SQLite が読み取りの索引として扱うので保証の範囲外）だけから作る。`DryRunSink::EMITS_REQUESTS = false` の核は、どの入力でもポート要求を 1 つも出さない（要求はすべて `RuntimeCore::request` を通り、そこで落とす。RR37-002）。要求を出す割当の経路（`dispatch_due`・ゲート対象の巡回・D3 の検査の要求）は、要求に伴う状態（問い合わせ・検査待ち）も登録せずに分岐する。ゲート対象のプールは許可された場合の割当を 1 本計画し、前の担当があるタスクは検査の要求（`WorktreeInspectionRequested` の監査行）と、続くスティールを計画に出す（計画の核は検査を実行できない）。確定するはずだったステップと Shell の行（Outbox 行・監査行）を `PlannedOperation` として積む。観測の取り込みに限ってメモリを進められるよう、`PersistedStep::planned` を `DryRunSink` に限って使う。割当の判定（`assign_one` とその下流。割当・スティール・引き継ぎと、引き継ぎに付随するエスカレーション）は計画に書くだけで取り込まない（`Assignment::Planned`）。計画の核は本番に無い `Assigned` のタスク・リース・発行済みの `epoch` を持たず、1 回の巡回ではリポジトリごとに先頭の 1 件だけを計画する。それ以外の確定が計画の核で `next_epoch` を進めようとしたら、`commit_step` は不整合として拒む。デーモンのループは入力ごとに計画を取り出し、`planned_operation` のログ行に出す。DB のファイルが無いとき、`StartupSequence::open_planning` は `HydrationInput::empty()`（新規に作った DB を読んだのと同じ状態）から核を組み、ファイルを作らない（SC-047）。
- **副作用の段階とポートの束**（`daemon.effects`、REQ-WS-038）：副作用の段階（`DaemonEffects::{Production, Observe, DryRun}`。CLI の旗と設定の厳しい方）で組み立て口を 1 つ選ぶ。`Production` は `ProductionPorts`（5 ポート）を組む。`Observe` は `ObserveAdapters` を組み、`GitHubGraphQlAdapter`・`HostBudgetMonitor`・`OrcaStatusReader`（`--from` を付けない `worker-show --dispatch --full --json` だけを組む）しか持たない。`PortBundle` を作れないので、観測モードから Orca の書き込み・Git 作業ツリーの操作・通知へは型の上で届かない。`DryRun` はポートを持たない。ループは読み取りを `ObservationPorts { github, host, orca: &mut dyn OrcaStatusPort }` で受け、本番は `PortBundle` から射影する（`OrcaPort: OrcaStatusPort`）。要求の配送には `PortBundle` が要るので、観測モードのループには配送の経路が無く、計画の核が要求を出したら不整合として止まる。観測（読む）ポートと効果（書く）ポートを分けるのは Imperative Shell の DDD の責務境界であり、Functional Core とその Lean の証明は変えない。
- **設定**：起動と再読込の両方が `read_config_bounded`（メタデータの長さで事前に拒否し、`take(MAX_INPUT_BYTES + 1)` で読み込み中の伸長も `CFG_TOO_LARGE`）を使う（REV28-009）。起動経路 `StartupOutcome` は設定の検証に通るまで DB を開かず、違反なら終了コード 2 と `<コード> <パス>: <理由>` の行を返す（SC-023・REV28-007）。再読込は現行設定の複製に `try_reload` を適用し、設定とプールの差分（削除 → 追加 → 枠の変更。新しいワーカーは `<orca_repo_id>-w<n>`）を `prepare_batch` で全部成功か全部失敗に準備し、`scheduler_meta.config_hash` と一緒に確定してから設定を差し替える。失敗時はドメインの表を変えず、計数（`config_reload_failures`）・監査行（`ConfigReloadRejected`）・`ReloadFailed` 通知の Outbox 行だけを残す（SC-025・SC-036・Q-3c-1）。起動直後の `Restarted` も同じ差分でプールを設定に揃え、揃えられない（停止中の設定変更が `Busy` のプールの削除や縮小を求める等）ときは Fail-First で `fatal` にして起動を止める。

### 4.2 永続ストア設計（SQLite WAL ＋ Transactional Outbox）

#### 採用根拠
`launchd` 常駐の単一ホストデーモンにおいて、ACID トランザクション、クラッシュ耐性、`FencingEpoch` の単調増加永続化、単一正本での `pause` 状態管理、および副作用の取りこぼし防止を満たす最小構成として SQLite（`journal_mode = WAL`、`synchronous = FULL`、`foreign_keys = ON`）を採用する（`REQ-WS-033`）。

#### テーブル概要

スキーマの正本は `crates/worksteal-runtime/src/storage/schema_ddl.rs` の `SCHEMA_DDL` である。全表を `STRICT` で作り、起動時に初期化する（未リリースのためマイグレーションは持たない）。

| テーブル名 | 主キー / 制約 | 保持内容 |
| --- | --- | --- |
| `scheduler_meta` | `id = 1 CHECK (id = 1)`、トリガ `scheduler_meta_epoch_monotonic`（`next_epoch` の後退を `ABORT`） | `next_epoch INTEGER NOT NULL CHECK (>= 1)`（単調増加カウンタ、`<= i64::MAX` 境界チェック対象）、`global_paused INTEGER NOT NULL`、`config_hash TEXT NOT NULL`、`commit_seq INTEGER NOT NULL`（確定済みステップ数。`PreparedStep` の楽観的並行制御に使う）、`orca_run_id TEXT`（配送を任せた Orca の Run。本番の起動時に `orca run-current` と照合し、違う Run で配送を始めた未完了の起動命令（`SpawnWorker`・`ResumeWorker` の `in_flight`・`failed_retry`。一度も配送していない `pending` は前の Run に冪等印が無いので数えない、REV47-001）が残っていれば終了コード 3 で止める。止まった後はデーモンを止めて `worksteal acknowledge-orca-run` で回復する（旧担当を照合できた場合だけ今の Run と監査行を記録する。終了確認済みのゲート対象は記録だけを再試行する）。未完了がなければ今の Run を記録する。冪等印 `ws-idem:` は Run の中でしか探せないため、二重起動の窓を閉じる。REV46-006。`--dry-run` は書かない） |
| `repo_state` | `repo_id TEXT PRIMARY KEY`、`repo_key INTEGER NOT NULL UNIQUE` | `max_workers INTEGER NOT NULL CHECK (BETWEEN 1 AND 64)`、`paused INTEGER NOT NULL`、`last_sync_at INTEGER` |
| `worker_slots` | `(repo_id, worker_id) PRIMARY KEY`、`worker_key INTEGER NOT NULL UNIQUE`（プール横断で一意）、`UNIQUE (repo_id, slot_order)` | `slot_order INTEGER`（`RepoPool.slots` の順）、`state TEXT`（`Idle` / `Busy` / `Draining` / `Faulted`）、`current_task TEXT` |
| `tasks` | `(repo_id, task_key) PRIMARY KEY`、`CHECK (length(task_key) = 26 AND task_key GLOB '[0-7]*')`、`UNIQUE (repo_id, task_order)`、部分一意インデックス `tasks_active_pr`（`UNIQUE (repo_id, pr_number) WHERE pr_number IS NOT NULL AND state != 'Completed'`） | `task_order INTEGER`（`RepoPool.tasks` の順）、`parent_issue INTEGER`、`state TEXT NOT NULL`、`priority_tier INTEGER NOT NULL`、`override_priority INTEGER`、`excluded_locally INTEGER NOT NULL`、`excluded_by_label INTEGER NOT NULL`、`pr_number INTEGER`、`pr_updated_at INTEGER`、`pr_merged_at INTEGER`、`unclosed_issue_notified INTEGER NOT NULL DEFAULT 0`、`attempts INTEGER NOT NULL`、`next_retry_at INTEGER`、`last_webhook_observed_at INTEGER`、`last_github_updated_at INTEGER`、`last_observed_github_state TEXT`（`Ejected(reason)` は `Ejected:<reason>`） |
| `task_issues` | `(repo_id, task_key, issue_number) PRIMARY KEY`、`FOREIGN KEY (repo_id, task_key) REFERENCES tasks ON DELETE CASCADE`、部分一意インデックス `task_issues_active`（`UNIQUE (repo_id, issue_number) WHERE is_active = 1`）、トリガ `tasks_sync_issue_activity`・`task_issues_activity_consistent`・`task_issues_activity_consistent_on_update` | `is_active INTEGER NOT NULL`（`tasks.state != 'Completed'` と常に一致。`AFTER UPDATE OF state ON tasks` トリガで同期し、挿入時と、`repo_id`・`task_key`・`is_active` の更新時（行の別タスクへの付け替えを含む）に不一致なら `ABORT`。アクティブタスク間の `issue_number` 重複帰属を DB 制約でも防止） |
| `task_blockers` | `(repo_id, task_key, issue_number) PRIMARY KEY`、`FOREIGN KEY ... ON DELETE CASCADE` | `blocked_by_issues` の正規化表（重複なし昇順を主キーで保証し、JSON 解析失敗という失敗様式を持たない） |
| `leases` | `(repo_id, task_key) PRIMARY KEY`、`UNIQUE (repo_id, worker_id)`、`epoch INTEGER NOT NULL UNIQUE`、トリガ `leases_epoch_below_next`・`leases_epoch_below_next_on_update`（`epoch >= scheduler_meta.next_epoch` を `ABORT`） | `worker_id TEXT NOT NULL`（`worker_slots` への外部キー）、`effective_activity_at INTEGER NOT NULL`、`grace_deadline INTEGER`、`worktree_path TEXT`（ドメイン外の列。同じタスク・同じ世代のリースの書き直しでは引き継ぐ） |
| `local_deques` | `(repo_id, worker_id, seq) PRIMARY KEY`、`UNIQUE (repo_id, task_key)`（全スロット横断で重複なし） | `task_key TEXT NOT NULL` |
| `global_queue_entries` | `(repo_id, seq) PRIMARY KEY`、`UNIQUE (repo_id, task_key)` | 同じ tier の中の投入順を保つ `GlobalPriorityQueue.entries` |
| `worker_dispatches` | `(repo_id, worker_id, epoch) PRIMARY KEY`、索引 `worker_dispatches_task (repo_id, task_key, epoch)` | `task_key TEXT NOT NULL CHECK (length(task_key) = 26)`（タスクから最新の担当ワーカーと世代を引く）、`dispatch_id TEXT`・`worktree_path TEXT`（起動命令を配送へ出した時点で空のまま書き、起動を確認したら埋める。応答を記録する前に落ちても前の担当がいたことは残る）、`request_id`、`started_at`（外部起動の冪等化と D3・Q13 の旧担当の特定） |
| `handover_plans` | `(repo_id, task_key) PRIMARY KEY` | 作業ツリー検査の結果の予約表（`worktree_state`・`safe4`・`decision` など、Core 外の Shell 状態）。段 3c では検査結果を `Launch` 行の配送内容と監査行に持ち、この表は使わない。プールの削除では行を消す |
| `outbox_entries` | `idempotency_key TEXT PRIMARY KEY`、`UNIQUE (commit_seq, effect_index)`、部分インデックス `outbox_entries_open`（未完了の行） | `commit_seq`・`effect_index`（配送順。ドメインの確定に伴う行はその確定の番号、Shell だけの小さなトランザクションの行は現在の `commit_seq` の空いている位置）、`repo_id TEXT`、`task_key TEXT`、`epoch INTEGER`、`effect_type TEXT`（`SpawnWorker` / `ResumeWorker` / `InterruptWorker` / `NotifyLieutenant`。Q13 の中断は `InterruptWorker`、引き継ぎ・再読込失敗・配送断念の通知は `NotifyLieutenant`）、`payload_json TEXT`（配送内容 `OutboxPayload` の唯一の JSON 表現。ワーカー・タスクは外部 ID、起動命令は作業ツリーの割当とモデルを含み、再起動後に同じ値へ戻す）、`status TEXT`（`pending` / `in_flight` / `delivered` / `failed_retry` / `dead_letter` / `superseded`。コミット時は `pending`）、`attempt INTEGER NOT NULL CHECK (attempt >= 0)`（コミット時は 0）、`next_at INTEGER`、`last_error_code TEXT`、`created_at INTEGER`（Transactional Outbox） |
| `webhook_dedup` | `delivery_id TEXT PRIMARY KEY` | `received_at INTEGER NOT NULL`、`payload_hash TEXT NOT NULL`（配送番号は取得元 repo の名前空間で記録し、保持期限を経過した完了済みの印を刈り込む） |
| `issue_observations` | `(repo, number) PRIMARY KEY` | 対応タスク、開閉、GitHub 更新時刻、取得開始時刻（4.7 節） |
| `webhook_refetch` | `delivery_id TEXT PRIMARY KEY`（受領印への外部キー） | 取得元、対象 Issue・PR、タスク、受領世代、必要な取得開始時刻、他の応答で観測を適用済みの対象を保持する（4.7 節） |
| `audit_events` | `id INTEGER PRIMARY KEY AUTOINCREMENT`、`CHECK (task_key IS NULL OR length(task_key) = 26)` | `commit_seq INTEGER`、`occurred_at INTEGER`、`repo_id TEXT`、`task_key TEXT`、`epoch INTEGER`、`event_type TEXT`（ドメインのイベント名、ゲートウェイ操作の `GatewayPoolAdded`・`GatewayPoolRemoved`・`GatewayMaxWorkersReloaded`・`GatewayWorkerRegistered`・`GatewayGlobalPauseChanged`・`GatewayHostBudgetChanged`（標本のたびではなく、`allows_dispatch` が変わったときだけ書く）、または Shell の `TransitionRejected`・`ConfigReloadRejected`・`WorktreeHandoverEscalated`・`WorktreeInspectionRequested`・`PoolReconciliationRejected`・`GitHubFetchFailed`・`WebhookUnknownRepo`・`GateRecordStartFailed`・`LaunchSupersededAfterAttempt`。`ConfigReloadRejected` の件数は再読込失敗の通知キーの通し番号を再起動をまたいで続けるのに使う）、`summary TEXT`（JSON。整数キーは `repo_id`・`worker_id`・ULID へ解決して書く。秘密値・差分本文を含めない） |

`SqliteStore::open` は、まず `PRAGMA application_id = 0x57535431`（`'WST1'`）・`PRAGMA user_version = 8`（`2` で `worker_dispatches` の `dispatch_id` を NULL 可にし `worktree_path` を足し、`3` で `scheduler_meta.orca_run_id`、`4` で受領印に対応する `webhook_refetch` 、`5` で `issue_observations` を追加し、`6` で配送ごとのIssue更新時刻下限、`7` でIssueごとの受領時所有者とPR証拠の適用先、`8` で保留配送の受領後に所有者が交代したIssueを保存。所属なしの観測を受けてもその配送の交代印は保持する。`7` 以前は `ForeignDatabase`）・`sqlite_schema` の件数で DB を識別する。他のアプリケーションの DB は何も書き換えずに `ForeignDatabase` で拒否する（WAL にも変えない）。識別が通ってから、接続ごとに `journal_mode = WAL`（戻り値が `wal` でなければ停止）、`synchronous = FULL`、`foreign_keys = ON`、`trusted_schema = OFF` を設定してそれぞれ読み戻し、違えば `PragmaMismatch` で停止する。担当履歴の照合索引 `outbox_entries_owner` は正規スキーマの一部であり、既存 DB では WAL の設定前に索引を含む指紋を照合する。そのあと `busy_timeout` を設定する。既存 DB は `sqlite_schema` の定義を `SCHEMA_DDL` から作った定義と比べ、違えば `STORE_SCHEMA_MISMATCH` で止める。いずれも終了コード 3 の Fail-First 停止とする。親ディレクトリは unix では 0700 で作る。`scheduler_meta.config_hash` は初期化時に空文字で入れ、更新は設定を適用する入口（段 3c）が明示的に行う。`SqliteStore::load` は全表を 1 つの読み取りトランザクション（`BEGIN DEFERRED`）で読み、単一のスナップショットを返す。

#### `CoreGateway` と copy-apply-swap

- `SchedulerState` を所有できるのは `crates/worksteal-runtime/src/core_gateway.rs` の `CoreGateway` だけである。外へは `&SchedulerState` しか渡さず、遷移は `GatewayCommand`（キー・スカラー・観測値だけを運び、集約の値は運ばない）で指示する。
- 1 ステップは `CoreGateway::prepare`（触るプールを複製して遷移を適用し、遷移後のプール・`next_epoch`・イベント・効果・キー対応表を持つ `PreparedStep` を返す。`self` は変えない）→ `SqliteStore::commit`（1 トランザクションで永続化し、成功したときだけ永続化の証明 `PersistedStep` を返す）→ `CoreGateway::commit`（`PersistedStep` だけを受け取り、メモリを差し替える）の順に進める。`PersistedStep` を作れるのは `storage` と dry-run の `DryRunSink`（計画したステップでメモリを進めるためだけの `PersistedStep::planned`）だけなので、本番の経路で永続化していないステップでメモリを替えることは型の上でできない。`SqliteStore::commit(step, &CommitBatch)` は Shell 側の行（Outbox 行・既存行の状態遷移・監査行・担当の履歴・Webhook の処理済み記録・`config_hash`）を同じトランザクションで書き、既存の冪等キーと重なって挿入しなかった行を受領証 `CommitReceipt` で返す。永続化が失敗すれば、`SqliteStore::commit` はエラーと元の `PreparedStep` を返し、メモリ状態は 1 ビットも変わらない。
- `PreparedStep` は準備時点の `commit_seq` を持つ。`SqliteStore::commit` は `UPDATE scheduler_meta ... WHERE commit_seq = <基点>` で、`CoreGateway::commit` は自身の `commit_seq` との比較で、古い基点のステップを拒否する（`StaleStep`）。
- `SqliteStore::open` は実体ごとに一意な識別子を発行し、`load` → `CoreGateway::hydrate` を通じて `PreparedStep` に刻む。`SqliteStore::commit` は別のストアから復元したゲートウェイのステップを書かず、`CoreGateway::commit` は別のストアで永続化したステップを確定しない（どちらも `ForeignStep`）。空の DB から作った 2 組のように `commit_seq` が同じでも、ステップを取り違えてメモリと DB がずれることはない。識別子は状態ではないので、別のストアから復元した 2 つのゲートウェイの状態は `scheduler()`・`interns()`・`commit_seq()` で比べる。
- `RepoId ⇔ RepoKey`・`WorkerId ⇔ WorkerKey` の `KeyInternTable` は `CoreGateway` が持ち、遷移後に存在するプールとスロットの対応だけを残す（永続化の正本は `repo_state.repo_key` と `worker_slots.worker_key`）。プールの追加とワーカーの登録で発行するキーは `KeyInternTable::begin_staging` の複製（`InternStaging`）に仮登録し、`PreparedStep` に載せて `CoreGateway::commit` で確定する。準備・永続化に失敗すれば仮登録ごと捨てる。
- `CoreGateway::prepare_batch` は複数のコマンドを順に適用した 1 つのステップを準備する（全部成功か全部失敗。再読込と起動時のプールの整合に使う）。イベントや効果を出してよいのは 1 プールだけである（`MixedOutcomes`）。`TickCommand::ScheduleOne { worker }` は `schedule_next` を試し、割り当てず空きがあれば同じ準備の中で `steal_task` を呼ぶ（発行する世代は最大 1 つ）。`plan_schedule` は 1 本割当を確定せずに試して効果を返す（`PoolControl::PlanSchedule`）。
- 起動時の `CoreGateway::hydrate` は、`SqliteStore::load` が返す行の DTO（`HydrationInput`。ドメインの集約は組まない）から `SchedulerState::new(host_budget, 永続化済みの next_epoch)` を作り、プールごとに `add_pool` を通す。`DuplicateRepoKey` → `DuplicateWorkerKey` → `StaleEpoch` → `PoolNotWellFormed` のいずれかで拒否されたら、Shell 側でどの整合条件が破れたかを列挙した診断を付けて終了コード 3 で停止する（自動修復はしない）。`host_budget` は永続化しない揮発値なので、呼び出し側が安全側の値で初期化する。

#### トランザクション境界・Transactional Outbox・クラッシュ復元
- 状態遷移、`task_issues` の登録および `is_active` 更新、リース更新、`next_epoch` 加算、`audit_events` 追記、および `outbox_entries`（Transactional Outbox）への未実行 `DomainEffect` 挿入は、必ず単一の SQLite トランザクション（`BEGIN IMMEDIATE`）内で原子コミットする。
- 書き込みの順序：まず `scheduler_meta`（`next_epoch`・`global_paused`・`commit_seq + 1`）を更新し、新しいリースの世代が旧 `next_epoch` と等しくても `leases_epoch_below_next` を通るようにする。次に触ったプールの行を子から親へ削除し、親から子へ入れ直す（`seq`・`task_order`・`slot_order` の UNIQUE は文ごとに検査されるため、行単位の更新では詰め直しで一時衝突する）。
- `outbox_entries` の冪等キー：`SpawnWorker` / `ResumeWorker` は `spawn:{repo_id}:{task_ulid}:{epoch}`、`InterruptWorker` は `interrupt:{repo_id}:{task_ulid}:{stale_epoch}`（ドメインの失効と Q13 の引き継ぎで同じ形なので重なれば 1 行にまとまる）、`NotifyLieutenant` は `notify:{repo_id}:{task_ulid}:{reason}:{commit_seq}:{effect_index}`、Q13 の引き継ぎ通知は `handover:{repo_id}:{task_ulid}:{new_epoch}`、再読込失敗の通知は `reload-failed:{active_hash}:{attempt_seq}`（`attempt_seq` は監査行 `ConfigReloadRejected` の件数から続ける）、配送断念の通知は `dead-letter:{元の行のキー}`、取り直しをあきらめたタスクの通知は `snapshot-unavailable:{repo_id}:{task_ulid}`。いずれも `IdempotencyKey` の上限 512 バイトに収まる（最長 258 バイト、配送断念の通知は 270 バイト。試験で確認）。
- 通常運転時はコミット直後に Outbox ディスパッチャが `outbox_entries`（`status = 'pending'`）を冪等キー付きで外部アダプタへ実行し、配送中は `in_flight`、完了後は `delivered`、再試行待ちは `failed_retry`（`attempt`・`next_at` を更新）、上限到達は `dead_letter`、無効になった起動命令は `superseded` へ更新する（`--dry-run` 時はトランザクション自体を書かず判定結果のみ出力）。
- デーモンがコミット直後にクラッシュして再起動した場合、起動時に `scheduler_meta.next_epoch` を巻き戻さず復元するとともに、`outbox_entries` に残存する未完了エントリ（`InterruptWorker`、`SpawnWorker`、`NotifyLieutenant` 等）を冪等キー付きで再ディスパッチし、副作用の永久消失を防止する。
- プール削除（`PoolCommand::Remove`）では `repo_state` と子の表（`worker_slots`・`tasks`・`task_issues`・`task_blockers`・`leases`・`local_deques`・`global_queue_entries`）と `handover_plans` の行を消す（RR27-003）。同じトランザクションで、そのプールの未完了（`pending`・`in_flight`・`failed_retry`）の起動命令（`SpawnWorker` / `ResumeWorker`）を `superseded` にする。中断（`InterruptWorker`）と通知（`NotifyLieutenant`）の行は残して配送する。削除は `Busy` のワーカーがいないときだけ許されるが、失効した旧担当が動き続けている可能性があり、中断を捨てるとそのワーカーが止まらないためである（通知は担当 Orca Bot への記録として届ける）。`worker_dispatches` は監査と履歴の行として残し、`outbox_entries`・`audit_events` の完了済みの行も消さない。
- `UNIQUE (repo_id, worker_id)`、`leases.epoch` の UNIQUE、アクティブ `task_issues` 部分一意インデックス、アクティブ `tasks.pr_number` 部分一意インデックス、`next_epoch` 単調トリガ、リース世代トリガ、および `worker_slots.worker_key` の UNIQUE により、1 ワーカーへの二重割当・Issue 二重帰属・PR 二重紐付け・世代の後退・プール横断のワーカー重複を DB 制約でも多重防御する。
- **整数境界規約**：`FencingEpoch(u64)`・時刻・Issue / PR 番号を SQLite `INTEGER`（符号付き 64 bit `i64`）へ永続化する際、永続層境界で `<= i64::MAX` の範囲検査を強制し符号反転を防止する（読み戻しの負値は破損として拒否する）。`TaskKey { hi: u64, lo: u64 }` は正規化大文字 26 文字 ULID（`TEXT`）として保存するため 64 bit 符号付き整数制約の影響を受けない。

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
| `WS-LINT-009` | `worksteal-domain` | `String` / `str` 文字列型、`Iterator` コンビネータ（`.iter().any()` / `.map()` / `.filter()` 等）、および高水準スライス操作（`slice::sort` / `sort_unstable` / `Vec::dedup` / `slice::binary_search` / `slice::contains` 等）の使用禁止（Aeneas 適合のため明示的インデックス `while` ループのみ許可） |
| `WS-LINT-010` | `worksteal-runtime` / `worksteal-cli`（非テストコード） | `core_state_confinement`：許可パス（`crates/worksteal-runtime/src/core_gateway.rs` と `core_gateway/` 配下）の外では、(a) ドメインの公開遷移関数 26 本の `use`（前置・改名を問わない）・2 セグメント以上のパス式、`use worksteal_domain::*`、`worksteal_domain` 自体の改名（`as`・`{self as …}`・`extern crate … as`）、(b) 固有名メソッド 7 本（`register_worker`・`recover_faulted_worker`・`enqueue_local_task`・`add_pool`・`set_global_paused`・`set_host_budget`・`remove_pool`）のメソッド呼び出しと UFCS、(c) 集約 8 型（`SchedulerState`・`RepoPool`・`Task`・`WorkerSlot`・`GlobalPriorityQueue`・`LocalDeque`・`Lease`・`RetryTracker`）への `&mut`、(d) 同 8 型の構造体リテラルと `::new` を禁止する。許可パスの中でも、(a') 遷移名の `pub use` / `pub(crate) use` による再公開と、集約型への公開 `type` 別名を禁止する。同じファイルの非公開の別名（`use … as`・`type`）はアイテムの順序によらず不動点まで解決し、別名を経由した再公開や、公開シグネチャ・フィールドでの `&mut` の受け渡し（関数ポインタの引数・戻り値を含む）も拒否する。`#[cfg(test)]` の付いたモジュール・アイテム・`impl` 内のアイテムは試験コードとして扱う（`cfg(any(test, …))`・`cfg(not(test))` は本番コード）。CLI に渡した絶対パスは実行ディレクトリからの相対パスに直してから許可パスを判定する。一般的な名前（`push_unique` など）は Shell 自前の型を誤検出するので名前では禁止せず、(c)(d) で守る |

許可パスは正規化した相対パスの区切り付き前方一致（`crates/worksteal-runtime/src/core_gateway.rs` か `crates/worksteal-runtime/src/core_gateway/`）で判定し、許可パスの外で `#[path = "…core_gateway…"]` により許可パスのファイルを読み込むことも違反とする。許可パスの外では、集約の改名 import（`use worksteal_domain::{RepoPool as P}`）と、右辺に集約を含む `type` 別名（非公開を含む）も違反とする。集約の検出は型の中を再帰的にたどり（参照・括弧・スライス・配列・タプル・ポインタ・ジェネリクス引数）、`&mut Vec<RepoPool>` なども捕まえる。`<worksteal_domain::SchedulerState>::add_pool` のような qself 付きのパスは、`qself` の型と末尾のセグメントの組で (b)(d) を判定する。許可パスの中では、ゲートウェイの外へ見えるアイテム（`pub`・`pub(crate)`、および `core_gateway.rs` 自身の `pub(super)`）の関数シグネチャ（トレイト実装を含む）・フィールドに `&mut` 集約を置くことと、集約を含む `type` 別名の公開を (a') の違反とする。式マクロ（`println!`・`format!`・`vec!`・`assert*!` など）の本体も、カンマ区切りの式として解析できれば同じ規則で検査する。`&mut` 集約の検出は、クロージャやトレイトオブジェクトの境界（`impl FnOnce(&mut RepoPool)`・`Box<dyn FnMut(&mut RepoPool)>`）、型パラメータの境界と `where` 節、関連型の束縛（`Target = …`）、`DerefMut`・`AsMut`・`BorrowMut` の型引数まで降りる。許可パスの中では、外へ見えるフィールド（公開列挙型の列挙子を含む）に集約を所有でも置かないこと、`Target` に集約を含む `Deref`/`DerefMut` を実装しないことも (a') とし、`pub(in …)` は常に外へ見えるものとして扱う。`#[path]` は `cfg_attr` の中に書いたものも検出する。

`WS-LINT-010` は `syn` による構文検査なので、型推論が要る経路、別ファイルで定義した別名、`macro_rules!` の本体、`include!` で取り込むコード、式として解析できないマクロ本体は検査できない。これらは型の設計（`CoreGateway` の非公開フィールドと `PersistedStep`）とレビューで守る。

`WS-LINT-010` の名前集合は `tools/syn-check/src/rules/core_confinement.rs` の公開定数で、規則とずれ検査（`tools/syn-check/tests/core_confinement_drift_tests.rs`）が同じ定数を読む。ずれ検査は `crates/worksteal-domain/src/` 配下を再帰的に読み、`lib.rs` の `pub use` と積を取ったうえで、第 1 引数が `&mut RepoPool` / `&mut SchedulerState` の公開自由関数、および `impl RepoPool` / `impl SchedulerState` の `&mut self` 公開メソッドの集合が定数と完全に一致することを確かめる（非公開モジュール `pool_queries` の補助関数は積で除く）。判定は名前集合への所属だけなので、Lean 証明とドリフトゲートの対象である `tools/syn-check/judge` には置かない。

### 4.4 MBT・PBT 検証境界設計

- **ITF 1:1 MBT リプレイハーネス**（`worksteal-runtime` テストスイート）：
  - Quint シミュレータ（`quint run --out-itf` / `--mbt`）が出力した JSON トレースを 1 ステップずつ読み込み、一時 SQLite WAL および決定論的モックポート（`FakeClock`, `FakeGitHubPort`, `FakeOrcaPort`, `FakeGitPort`, `FakeHostBudgetPort`, `FakeNotifierPort`）を注入した `worksteal-runtime`＋`worksteal-domain` へ再生する。
  - 各ステップ終了後、抽象化関数を通じて観察可能な状態（割当タスク集合、ワーカー状態、最新 `epoch`、`Escalated` 集合、キュー優先順、Outbox 状態）が ITF トレースの期待状態と 1:1 で一致することを検証する（`REQ-WS-029`）。
- **境界 PBT（Property-Based Testing）**：
  - **YAML 設定 PBT**：構文破損、アンカー爆弾、未知キー、型不一致、負数／ゼロ、禁止モデル混入、重複リポジトリ／重複 `orca_repo_id`／重複 `local_clone_path` に対してパニックせず確実に検証エラーを返すこと（詳細は [config-schema.md](config-schema.md) 第 4 章）。
  - **生 Webhook ペイロード PBT**：不正署名、巨大ボディ、欠損フィールド、重複・順序逆転イベント列に対してパニックせず冪等収束すること。
  - **GitHub GraphQL JSON PBT**：null 混入、空ページ、異常な DAG 循環参照（`A blocked by B` かつ `B blocked by A`）に対してパニックせず安全に `Blocked` / `Escalated` へ収束すること。
  - **クラッシュ再起動 PBT**（`tests/crash_restart.rs`、R1〜R8）：操作は投入・割当・完了報告・失敗・時刻の経過・配送・観測（Issue を閉じる Webhook）・再読込（`max_workers` の拡大）と、5 つのクラッシュ点（`BeforeCommit`・`AfterCommitBeforeSwap`・`AfterInFlightBeforeDelivery`・`AfterDeliveryBeforeRecord`・`PersistSide`）。発火したクラッシュ点だけを数え、5 点すべてが仕事中に発火することを別の試験で確かめる。既存のR5・R6は応答喪失後の監査または中断までを検査する。4.5 節の受け入れでは、さらに送信開始の可能性を保存した後の停止で義務が残り、照合前の新規送信が0回であることを検査する。
  - **ULID 境界 PBT**：26 文字以外の長さ、Crockford Base32 以外の禁止文字（`I`, `L`, `O`, `U` 等）、先頭文字 `'8'` 以上による 128 bit 範囲超過に対してパニックせず厳格に拒否し、正当な ULID については文字列 ⇔ `TaskKey { hi, lo }` の往復変換および時系列辞書順の完全保存を検証すること。

### 4.5 未起動の最終認可（SC-044）

起動を「準備中」「送信開始の可能性あり」「dispatch 確定・記録待ち」「完了」で管理する。準備・外部照会の完了だけでは送信権を与えない。単一ライターが、制御入力と最終認可を同じ順序に並べる。準備後に届いた設定再読込、pause、権限・予算・リース変更を先に取り込み、固定した起動内容と現在の許可条件を突き合わせる。ゲート応答を配送キー・世代・設定版に対応付け、照会中の変更で失効した許可は取り直す。

最終認可の順序点は、起動キー・作業ツリー・世代に結び付いた「送信開始の可能性あり」の永続確定とする。確定失敗時は送信しない。確定に成功した処理だけが、別入力の受理や追加の準備を挟まず起動送信を開始する。この直前までの拒否は送信も試行消費も0回、この確定から外部応答の保存までの停止は同じキーで照合する。空一覧や終端失敗で未起動へ戻さない。再起動をまたいで照合由来・由来不明の会計待ちは全体を保留し、直接応答由来の会計待ちは同じタスクとゲート対象を保留する。会計待ちから行える操作は記録だけである。

### 4.6 停止命令に固定する通知先（SC-045）

ドメイン効果の変換と引き継ぎ時の停止命令作成の両方で、命令キー・旧担当・世代とともに元repoの通知先を保存する。停止を断念する取引で、保存先を複写した失敗通知を確定する。通知の再試行もその内容を使う。同名repoの再登録や設定の並べ替えで宛先を引き直すと元担当の同一性を失う。宛先欄を欠く既存行も復元し、明示された運用先があればそこへ固定する。指定がなければ、元repo・命令キー・宛先欠落を未解決として永続化し、自動送信は0回とする。

### 4.7 Webhook の再取得と完了（SC-046）

受信の取引で重複印と未完了義務（配送キー、repo、対象PR・Issue集合、受信順序・必要な鮮度）をともに作る。一方だけを確定できない。取得開始時に義務キーと対象・受信世代を固定し、応答にも引き継ぐ。同時刻の受信も順序で識別する。新着E3は同じ対象でも別義務となり、先行E2の完了対象には入らない。

観測適用と対応する義務の完了を一つの取引で確定する。失敗、部分応答、鮮度不足は再取得対象に残す。旧応答を棄却した場合、同じ対象の全要素で当該義務の下限を満たす適用済み観測が永続状態から確認できれば、その義務だけ完了できる。応答到着時刻を鮮度の代用にしない。再起動と期限到来で未完了集合を走査し、取得済みでも未確定なら再取得する。重複印の保持期限は未完了義務に適用しない。期限後の再送も既存の義務キーと冪等な観測適用で収束させる。

Issue の開閉は repo と番号をキーに、対応タスク、GitHub 更新時刻、取得開始時刻とともに保存する。PR 未紐付けタスクで一部・最後・全件の所属 Issue が閉じても、リンク、担当、リース、epoch と状態を維持する。マージ後の全所属 Issue 確認と猶予通知、担当からの完了報告は従来の条件に従う。所属なしの閉鎖はタスクを作らない。取得時に固定した配送・世代について対象ごとの適用を照合する。部分応答でも反映可能な別タスクは進め、未反映対象の義務は残す。再オープンより古い閉鎖で証拠を更新しない。

重複対象への新着は重なる Issue だけの必要取得時刻を更新する。取得元の配送キーと不変の受信順序、発行時の世代を照合し、先行義務の証拠を調べるときには対象ごとの適用印、所属、保存済み取得時刻をすべて検査する。受信順序は同じ秒の通知を区別し、GitHub 更新時刻は同じ Issue の開閉の逆行を防ぐ。再起動時は未取得を優先し、以降は期限順で各回最大8件を発行する。

棄却した先行取得が当該 Issue のより新しい更新時刻を示す場合、先行配送の必要更新時刻に記録する。後続配送の取得時刻だけではこの下限を満たさない。ポーリングと閉鎖確認も対象ごとの鮮度を判定し、採用した観測、ラベル変更、状態遷移を同一取引で保存する。
