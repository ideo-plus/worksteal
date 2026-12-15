# `worksteal` clean-room Quint 形式仕様（`verification/quint/`）

> 言語: [English](README.md) | **日本語**
>
> 本書は英語正本（[README.md](README.md)）の日本語訳である。両版に差異がある場合は、英語正本である [README.md](README.md) を優先する。

本ディレクトリは、[docs/spec/srs.md](../../docs/spec/srs.md)（`REQ-WS-001`〜`REQ-WS-037`）および [features/](../../features/)（`SC-001`〜`SC-043`）**のみ**を入力として構築した、clean-room 方式の Quint 形式仕様・有界検証モジュール・受け入れテスト・ミュータント仕様群である。

- **仕様汚染防止（clean-room 原則）**：Rust 実装および実装設計文書を参照せず、要求仕様書と Gherkin シナリオのみから状態・遷移・不変条件・時相性質を導出した。
- **Veil 予約語衝突回避**：Veil 変換との互換性のため、全 `.qnt` ファイルにおいて識別子名 `invariant` を一切使用せず、`inv` および `*Inv` を使用する。

## 1. ファイル構成

| ファイル | 役割 |
| --- | --- |
| [worksteal.qnt](worksteal.qnt) | 本体形式仕様（型・有限定数・純粋判定関数・状態変数・全 31 ドメイン action［`init`/`step` 含め 33］・12 非空虚不変条件＋合成 `inv`・5 witness・2 時相性質） |
| [worksteal_bounded.qnt](worksteal_bounded.qnt) | TLC / Veil / 深深度 Apalache 向けの有界有限状態検証モジュール（`MAX_EPOCH=3`, `MAX_TIME=3`, `max_attempts=2`, 2 タスク・2 ワーカー・12 不変条件・5 witness・2 時相性質） |
| [worksteal_tests.qnt](worksteal_tests.qnt) | Gherkin シナリオ（`SC-001`〜`SC-043`）由来の決定論的 `run *Test` 47 本（うちガード遮断の否定 `.fail()` テスト 11 本）および全 31 ドメイン action 到達性検証 |
| [mutants/](mutants/) | 全 12 不変条件を 1 件ずつ意図的に破るミュータント仕様 12 本（自己申告カウンタ依存 0） |
| [../lean-veil/README.md](../lean-veil/README.md) | 仕様側 Lean 4（Veil）の隔離環境構成・Veil 表記規則・実測結果 |

---

## 2. 空虚仕様防止 4 条件の実測証跡

### 条件 1：ミュータント仕様 12 / 12 本での不変条件違反（`[violation]`）検出

`.github/workflows/ci.yml` の `quint-check` と同一ロジック（`quint run --max-samples=200 --invariant=targetInv <mutant>`、`quint 0.35.0`）により、全 12 不変条件に対応する 12 本すべてのミュータント仕様で 100% `[violation]` を検出した。自己申告の違反カウンタは一切使用せず、すべて実状態および本体 action が記録するゴースト観測状態（`accepted_epoch_ops`, `restricted_requested`, `dispatch_snapshots`, `handover_snapshots`）の破綻として検出している。

| ミュータント仕様 | 破壊対象不変条件 | 意図的に混入した欠陥 | 実測結果 |
| --- | --- | --- | --- |
| [mutant_double_assignment.qnt](mutants/mutant_double_assignment.qnt) | `noDoubleAssignmentInv` | `Assigned` 済みタスクの二重割当を許可 | `[violation]`（64ms） |
| [mutant_repo_worker_cap.qnt](mutants/mutant_repo_worker_cap.qnt) | `repoWorkerCapInv` | `Busy` 数を下回る `max_workers` 縮小 `reload` を許可 | `[violation]`（78ms） |
| [mutant_stale_epoch.qnt](mutants/mutant_stale_epoch.qnt) | `staleEpochRejectedInv` | 旧 `epoch` による完了報告を受理（ゴースト `accepted_epoch_ops` で検出） | `[violation]`（60ms） |
| [mutant_blocked_assigned.qnt](mutants/mutant_blocked_assigned.qnt) | `blockedNeverAssignedInv` | 未解決外部依存を持つ `Blocked` タスクを割当 | `[violation]`（62ms） |
| [mutant_poison_pill.qnt](mutants/mutant_poison_pill.qnt) | `poisonPillEscalatedInv` | `attempts >= max_attempts` 到達後も `Queued` へ戻す | `[violation]`（61ms） |
| [mutant_issue_disjointness.qnt](mutants/mutant_issue_disjointness.qnt) | `issueDisjointnessInv` | アクティブタスク間の `linked_issues` 重複登録を許可 | `[violation]`（59ms） |
| [mutant_pr_uniqueness.qnt](mutants/mutant_pr_uniqueness.qnt) | `prUniquenessInv` | アクティブタスク間の同一 `pr_number` 紐付けを許可 | `[violation]`（66ms） |
| [mutant_restricted_action.qnt](mutants/mutant_restricted_action.qnt) | `noRestrictedAutoActionInv` | 禁止操作要求後も `Escalated` へ遷移させず `Assigned` を維持（ゴースト `restricted_requested` で検出） | `[violation]`（56ms） |
| [mutant_unpushed_diff_loss.qnt](mutants/mutant_unpushed_diff_loss.qnt) | `noUnpushedDiffLossInv` | 未 push 差分残存かつ安全条件未充足時に `WtNewFromBase` を実行（タスク状態＋ゴースト `handover_snapshots` で検出） | `[violation]`（59ms） |
| [mutant_task_key_unique.qnt](mutants/mutant_task_key_unique.qnt) | `taskKeyUniqueInv` | 既存タスクエントリのサロゲートキーを不整合なキーへ上書き | `[violation]`（54ms） |
| [mutant_merge_queue_release.qnt](mutants/mutant_merge_queue_release.qnt) | `mergeQueueAndTerminalReleaseInv` | `InMergeQueue` 遷移時にワーカーリースを未解放のまま残す | `[violation]`（75ms） |
| [mutant_safety_rail.qnt](mutants/mutant_safety_rail.qnt) | `safetyRailInv` | `global_paused == true` 中にタスクを割当（ゴースト `dispatch_snapshots` で検出） | `[violation]`（61ms） |

### 条件 2：全 31 ドメイン action の到達可能性・Gherkin シナリオ再生・Witness 到達確認

- `quint test`（`quint 0.35.0`）：
  - `worksteal.qnt`：1 / 1 通過（40ms）
  - `worksteal_bounded.qnt`：1 / 1 通過（19ms）
  - `worksteal_tests.qnt`：**47 / 47 通過（5182ms）**（ガード遮断 `.fail()` テスト 11 本を含む）
- 以下の全 31 ドメイン action（`init`・`step` 除く）がテストシナリオ上で到達・発火することを確認済み：
  - タスク登録・同期・依存追加・優先度・除外（7 本）：`enqueueTask`, `syncGitHubCloseIssue`, `syncGitHubAddBlocker`, `setTaskExcluded`, `reprioritizeTask`, `promoteStalePr`, `pushToLocalDeque`
  - 割当・スティーリング・ドライラン・PR 紐付け・作業ツリー（5 本）：`assignTask`, `dryRunEvaluate`, `stealTask`, `attachPr`, `updateWorktreeState`
  - 複合ハートビート・タイムアウト・バックオフ（5 本）：`heartbeatExtend`, `heartbeatObserveIdle`, `heartbeatFastFail`, `heartbeatExpireLease`, `cooldownExpire`
  - フェンシング・観測・閉じ漏れ・禁止操作・手動解決（6 本）：`reportComplete`, `verifyPushGate`, `observeGitHub`（4 種別＋重複／遅延／順序逆転／タスク別 `last_webhook_observed_at` による `stalePoll` 無視）, `checkIssueCloseGrace`, `requestRestrictedAction`（禁止 5 領域すべて）, `manualResolveEscalated`（完了／復帰双方）
  - 運用安全網・復元・時刻進行（8 本）：`setGlobalPause`, `setRepoPause`, `setDryRun`, `reloadRepoConfig`（正常・スキーマ不正・枠縮小拒否）, `updateHostResources`, `recoverWorker`, `daemonRestart`, `advanceTime`
- **ランダム探索 Witness 実測（`quint run --witnesses`）**：
  - `worksteal_bounded.qnt`（2000 サンプル × 25 ステップ、146ms、違反 0）：**5 / 5 witness すべて非ゼロ到達**
    - `stealWitness`: 74 / 2000（3.70%）
    - `poisonPillEscalatedWitness`: 25 / 2000（1.25%）
    - `mqDroppedWitness`: 66 / 2000（3.30%）
    - `issueCloseWarnedWitness`: 21 / 2000（1.05%）
    - `stalePollDroppedWitness`: 127 / 2000（6.35%）
  - `worksteal.qnt`（5000 サンプル × 120 ステップ、3800ms、違反 0）：`stealWitness`（8/5000）、`mqDroppedWitness`（16/5000）、`issueCloseWarnedWitness`（25/5000）、`stalePollDroppedWitness`（618/5000）が到達。3 回連続失敗＋2 回スティーリングの 11〜12 ステップ鎖（`poisonPillEscalatedWitness`）は 31 action の一様ランダム探索では希少経路となるため、`worksteal_tests.qnt`（`sc019PoisonPillAndManualResolveTest`）および `worksteal_bounded.qnt`（1.25% 到達・Veil 58.26M 状態全探索）で網羅確認している。

### 条件 3：状態変数・action・不変条件と要件・シナリオ・実装責務の対応表

#### 3.1 状態変数と実装の抽象責務

| Quint 状態変数 | 抽象モデル上の意味 | 実装（Functional Core / Shell）の抽象責務 |
| --- | --- | --- |
| `tasks: TaskKey -> Task` | ULID サロゲートキーで一意管理されるタスク台帳（`linked_issues`, `parent_issue`, `pr_number`, 優先度, リース, `last_worker`, 試行回数, `last_webhook_observed_at`, 作業ツリー状態） | ドメイン集約（タスク台帳・依存/排他性検証）および SQLite WAL 永続テーブル |
| `workers: WorkerId -> Worker` | リポジトリ単位に隔離されたワーカー状態（`Idle`/`Busy`/`Faulted`、`local_deque`［全ワーカー横断重複禁止・割当/スティール時全除去］、`interrupted_epochs`） | リポジトリ別ワーカープール管理および Orca ワーカー制御アダプタ |
| `repo_configs: RepoId -> RepoConfig` | リポジトリ別設定（`max_workers`, `paused`, `unpushed_diff_policy`, ハートビート／猶予／リトライ上限） | `worksteal.yaml` 検証済み設定値および原子的 `reload` 管理 |
| `global_paused`, `dry_run` | デーモン全体一時停止フラグおよび副作用ゼロ評価モード | CLI / デーモン運用安全網フラグ |
| `host_res: HostResources` | `kern.num_files`（permille）・同時 Lean ビルド数・同時 Apalache 実行数 | macOS `sysctl` / `heavy-queue status` ホスト資源監視境界 |
| `github: GitHubState` | GitHub 一次真実（`closed_issues`, `bug_issues`, `issue_blocked_by` DAG） | GitHub GraphQL ポーリングおよびローカル Webhook 正規化層 |
| `next_epoch: Epoch` | 単調増加フェンシング世代カウンタ | SQLite WAL 原子永続化される世代トークン発行器 |
| `now: Time` | 抽象秒カウンタ | 決定論的クロック注入 |
| `metrics: MetricsAndSafety` | 拒否回数・通知回数・Webhook 重複排除 | Prometheus `/metrics` 計数および担当 Orca Bot 通知エフェクト |
| `ghost: GhostObs` | 仕様検証用ゴースト観測状態（`accepted_epoch_ops`, `restricted_requested`, `dispatch_snapshots`, `handover_snapshots`, `stale_poll_dropped`） | 仕様側のみの不変条件観測補助（実装不要） |

#### 3.2 不変条件 12 件と要件・シナリオ対応

| 不変条件名（`worksteal.qnt`） | 検証する性質 | 対応 SRS 要求 | 対応 Gherkin シナリオ |
| --- | --- | --- | --- |
| `noDoubleAssignmentInv` | 二重割当 0・タスクとワーカーのリース全単射・リポジトリ隔離 | `REQ-WS-005`, `REQ-WS-014` | `SC-011`, `SC-028` |
| `repoWorkerCapInv` | リポジトリ別 `Busy <= max_workers`（縮小 `reload` 拒否含む） | `REQ-WS-006`, `REQ-WS-032` | `SC-002`, `SC-028`, `SC-036` |
| `staleEpochRejectedInv` | 受理済み操作の全件 `submitted_epoch == lease_epoch`・有効リース `epoch` ペアワイズ一意性 | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-033` | `SC-012`, `SC-013`, `SC-035` |
| `blockedNeverAssignedInv` | 未解決外部 `blocked_by_issues` を持つタスクの不着手 | `REQ-WS-008`, `REQ-WS-035` | `SC-003`, `SC-038` |
| `poisonPillEscalatedInv` | 連続失敗・スティール上限到達時は必ず `Escalated`、超過で再割当不可 | `REQ-WS-024`, `REQ-WS-026` | `SC-019` |
| `issueDisjointnessInv` | アクティブ（未完了）タスク間の `linked_issues` 排他性 | `REQ-WS-034` | `SC-037`, `SC-040` |
| `prUniquenessInv` | アクティブ（未完了）タスク間の `Some(pr_number)` 一意性 | `REQ-WS-034` | `SC-037`, `SC-041` |
| `noRestrictedAutoActionInv` | 禁止操作要求タスクが手動解決まで常に `Escalated`＋`EscRestrictedAction`＋リース非保持 | `REQ-WS-004`, `REQ-WS-025` | `SC-020`, `SC-021` |
| `noUnpushedDiffLossInv` | 未 push ローカル差分残存時の新規 worktree 作成・差分黙殺 0（`handover_snapshots` 含む） | `REQ-WS-023` | `SC-017`, `SC-018` |
| `taskKeyUniqueInv` | サロゲートキー `TaskKey` の一意性および重複投入拒否 | `REQ-WS-034` | `SC-037` |
| `mergeQueueAndTerminalReleaseInv` | `InMergeQueue` / `AwaitingIssueClose` / `Completed` / `Escalated` のリース非保持 | `REQ-WS-012`, `REQ-WS-037` | `SC-005`, `SC-042`, `SC-043` |
| `safetyRailInv` | 全割当・スティーリング実行時の `!dry_run && !global_paused && !repo_paused && host_ok` 成立 | `REQ-WS-002`, `REQ-WS-003`, `REQ-WS-007` | `SC-026`, `SC-027`, `SC-029` |

#### 3.3 要求・シナリオ別検証境界の整理

- **Quint 仕様で直接再生・検査済み**：`SC-001`〜`SC-021`, `SC-025`〜`SC-032`, `SC-035`〜`SC-043`（`REQ-WS-001`〜`026`, `REQ-WS-028`, `REQ-WS-032`〜`037`）。ただし `SC-018` で検査済みなのはドメインの遷移だけである（以下参照）。
- **`SC-018` の Quint・MBT の対象と対象外**：
  - 対象：`sc018WorktreeUnpushedUnsafeEscalateTest` とその MBT トレース（`traces/main/sc018WorktreeUnpushedUnsafeEscalateTest.steps.json`）で、`Escalated` への遷移、理由 `EscUnpushedDiffUnsafe`、担当の Orca Bot への通知 1 件、差分の保全を検査する。
  - 対象外：通知本文への元の作業ツリーのパスの載せ方、生成時の `escalation.target_bot`・経路への固定、宛先・経路の変更・削除・無効な名前・`Rejected`・`Malformed` のときの保留と試行の非消費、上限に達した一時エラーでの保留、ログ・メトリクス・診断への非露出。これらは Outbox の配送（Imperative Shell）の振る舞いで、モデルの状態に Outbox・設定の再読込・配送の結果を持たないため、Quint・MBT では検査していない。
  - 代わりの検査：`crates/worksteal-runtime/tests/shell/sc018_notice_scenarios.rs` の `sc_018_*`（保留・再起動・設定の変更と復旧・`Rejected` の保留・`sc_018_a_malformed_send_holds_without_spending_attempts`・`sc_018_unavailable_respects_backoff_and_holds_at_the_limit`・`sc_018_alternating_failures_beyond_the_limit_never_abandon_the_path_notice`・`sc_018_notices_without_a_path_keep_the_existing_limits`・別の配送の進行・保存失敗・ログ・`sc_018_a_type_mismatched_row_never_echoes_the_path_in_diagnostics`）、`tests/orca_adapter.rs` の `sc_018_*`（本文・引数・経路・宛先名の規則の一致・`ok:false`）、`src/outbox/stored_payload.rs` の単体試験（保存形式）。
- **Quint モデル外：** Imperative Shell / PBT / AST リンタ境界で検証
  - `SC-022`, `SC-023`, `SC-024`（`REQ-WS-031`）：起動時 YAML 構文・未知キー・型・`forbidden_models` グロブ照合の境界検証（PBT 対象）。
  - `SC-033`（`REQ-WS-027`, `REQ-WS-029`）：Rust Functional Core の Lean 4 7 定理および `worksteal-lint`（`syn` AST リンタ）・ITF 1:1 MBT リプレイ。
  - `SC-034`（`REQ-WS-030`）：HTTP `GET /metrics` 公開およびトークン非露出ログ検査。
  - `SC-047`（`REQ-WS-002`）：状態 DB のファイルが無いときの `--dry-run` の起動（モデルには DB のファイルの概念が無く、`init` が空の初期状態に当たる。空の初期状態が新規に作った DB と一致すること、ファイルを作らないことは Rust の試験で確かめる）。

---

## 3. 探索範囲・有限定数・弱公正性前提・実測結果・限界（条件 4）

### 3.1 モデル定数と探索上限

| パラメータ | 本体（`worksteal.qnt`） | 有界版（`worksteal_bounded.qnt`） |
| --- | --- | --- |
| `REPOS` / `WORKERS` | `Set(1, 2)` / `Set(1, 2, 3)` | 単一プール / `Set(1, 2)` |
| `TASK_KEYS` / `ISSUES` / `PRS` | `Set(1..4)` / `Set(1..6)` / `Set(1..4)` | `Set(1, 2)` / `Set(1, 2)` / `Set(1, 2)` |
| `max_attempts` | `3` | `2` |
| `MAX_EPOCH` / `MAX_TIME` | 無界 | `3` / `3`（有限状態閉包） |
| `action step` 分岐設計 | 全 `nondet` を `any { ... }` 各ブランチ内へ局所化 | 全 `nondet` を各ブランチ内へ局所化 |

### 3.2 結果整合（Liveness / 時相性質）と弱公正性前提

[worksteal.qnt](worksteal.qnt) および [worksteal_bounded.qnt](worksteal_bounded.qnt) に以下の 2 つの時相性質を定義した。

1. `noExecutableTaskLostTemporal`：すべての実行可能タスクが、最終的に `Assigned`・`Completed`・`Escalated`・除外のいずれかへ到達すること。
2. `awaitingIssueCloseResolvesTemporal`：すべての `AwaitingIssueClose` タスクが、最終的に `Completed` または閉じ漏れ警告発行済み（`issue_close_warned`）へ到達すること。

**弱公正性前提（Weak Fairness Assumptions）**：
- スケジューラ評価（`assignTask` / `stealTask`）、定期リコンシリエーション（`observeGitHub` / `syncGitHubCloseIssue`）、`checkIssueCloseGrace`、および時刻進行（`advanceTime` / `tick`）に弱公正性を仮定する。
- `paused` が永続滞留しないこと、およびホスト資源が上限超過状態に永続滞留せず有限時間で回復することを仮定する。
- `quint verify --backend=tlc --temporal=...` で自動生成される TLC 設定は `INIT`/`NEXT` のみを出力し `SPECIFICATION`（弱公正性制約）を付与しないため、TLC は実際に State 8 で `Stuttering` 反例を報告する（SRS §8.2 の弱公正性前提が不可欠であることの実証結果）。

### 3.3 実測結果一覧（`quint 0.35.0`）

| 検証手段 | 実行コマンド（抜粋） | 実測結果 | 対象・探索範囲・位置付け |
| --- | --- | --- | --- |
| Quint 型検査 | `quint typecheck verification/quint/**/*.qnt` | 全 15 ファイル通過（エラー・警告 0） | 本体 1＋有界 1＋テスト 1＋ミュータント 12 |
| Quint 決定論テスト | `quint test`（非ミュータント 3 ファイル） | `worksteal`: 1/1（40ms）、`worksteal_bounded`: 1/1（19ms）、`worksteal_tests`: 47/47（5182ms） | Gherkin シナリオ再生＋ガード否定 `.fail()` 11 本＋全 31 action 到達 |
| ミュータント検査 | `quint run --max-samples=200 --invariant=targetInv <mutant>` | 12 / 12 `[violation]` 検出（54〜78ms） | 全 12 不変条件の負対照（自己申告カウンタ 0） |
| Witness ランダム探索 | `quint run --max-samples=2000 --max-steps=25 --invariant=inv --witnesses ... worksteal_bounded.qnt` | `[ok] No violation found`（146ms, 13699 traces/s）、5/5 witness 到達（1.05〜6.35%） | `worksteal_bounded.qnt` 全 12 不変条件＋主要 5 遷移 |
| 本体ランダム探索 | `quint run --max-samples=5000 --max-steps=120 --invariant=inv --witnesses ... worksteal.qnt` | `[ok] No violation found`（3800ms, 1316 traces/s）、4/5 witness 到達 | `worksteal.qnt` 全 12 不変条件 |
| Apalache 記号検査（有界版） | `heavy-queue run --kind apalache -- quint verify --backend=apalache --max-steps=4 --invariant=inv verification/quint/worksteal_bounded.qnt` | `The outcome is: NoError` / `[ok] No violation found`（24681ms, Apalache 0.62.4, VC 21 件, 遷移 16 本） | `worksteal_bounded.qnt` 全 12 不変条件・4 ステップ有界記号探索 |
| Apalache 記号検査（本体） | `heavy-queue run --kind apalache -- quint verify --backend=apalache --max-steps=3 --invariant=inv verification/quint/worksteal.qnt` | `The outcome is: NoError` / `[ok] No violation found`（103759ms, Apalache 0.62.4, VC 26 件, 遷移 71 本） | `worksteal.qnt` 全 12 不変条件・3 ステップ有界記号探索（`nondet` 局所化前は 4 ステップに 1965 秒） |
| TLC 明示状態検査（有界版・安全性） | `heavy-queue run --kind apalache -- timeout 180 quint verify --backend=tlc --invariant=inv verification/quint/worksteal_bounded.qnt` | TLC2 v2.19：180 秒上限内で **47,926,485 生成状態 / 17,023,664 固有状態（深さ 18）** 探索・違反 0 件（上限到達により途中打ち切り） | `worksteal_bounded.qnt` 明示状態 BFS |
| TLC 時相検査（有界版） | `heavy-queue run --kind apalache -- quint verify --backend=tlc --temporal=noExecutableTaskLostTemporal,awaitingIssueCloseResolvesTemporal verification/quint/worksteal_bounded.qnt` | State 8 `Stuttering` 反例（3623ms、91,312 固有状態） | Quint 生成 TLC 設定に `WF` 制約が無いため無公正 stuttering を検出（弱公正性前提の必要性を実証） |
| Veil 全状態検査（有界版） | `heavy-queue run --kind lean -- quint verify --backend=veil --invariant=inv verification/quint/worksteal_bounded.qnt`（Lean `v4.35.0`） | **`[Veil] Explored 58260880 states.` / `[ok] No violation found`（222311ms）** | **Veil 表記規則**：`--backend veil`（`#model_check compiled`）による **Lean カーネル未検証の全状態検査**（対象：`verification/quint/worksteal_bounded.qnt` の `inv`。Lean カーネル検証済み証明および Rust 実装の証明ではない） |

### 3.4 探索範囲外の限界

1. **Apalache 有界ステップ深度の限界**：Apalache `--max-steps=3`（本体）および `--max-steps=4`（有界版）では、5〜12 ステップを要する長大なマルチステップ鎖（マージキュー投入→脱落→スティーリング［6 ステップ］、fast-fail→Cooldown→スティーリング［6 ステップ］、ポイズンピル 3 回上限 `Escalated`［11〜12 ステップ］、`AwaitingIssueClose` 猶予超過警告［5 ステップ］、滞留 PR 昇格［9 ステップ以上］）は単一 Apalache 実行では到達しない。これらの長鎖は、Veil 全状態検査（`worksteal_bounded.qnt` の 58,260,880 状態全探索）、ランダムシミュレーション（120 ステップ × 5000 サンプル）、および決定論的受け入れテスト 47 本で補完し、無界ステップに対する完全証明は後続段の Lean 4（Veil `--proofs`/`#updr` および Aeneas 7 定理）で担う。
2. **時相性質（Liveness）の公正性制約**：Quint CLI から TLC へ渡す設定には `WF`（弱公正性）を直接埋め込めないため、時相性質の完全検査には弱公正性付き TLA+ `SPECIFICATION` の明示構成が必要である。
3. **外部境界・TCB**：ネットワーク I/O、GitHub API 実仕様、Orca CLI 実プロセス、ファイルシステム障害、および `git push --no-verify` によるローカル `pre-push` フック迂回はモデル境界外である。

---

## 4. Imperative Shell 境界（配送回復・停止）独立 Quint モデルと Shell 専用 ITF リプレイ（Issue #51）

既存の割当モデル（[worksteal.qnt](worksteal.qnt)）および Lean 4 検証対象（`worksteal-domain`）を一切改変せず、配送回復と停止の Imperative Shell 境界を独立した Quint モデル（[shell_delivery_stop/](shell_delivery_stop/)）として分離構築した。

- **ファイル構成**：
  - [shell_delivery_stop/shell_delivery_stop.qnt](shell_delivery_stop/shell_delivery_stop.qnt)：外部起動要求（`requestStart`）・外部結果判明（`resolveExternalStart`）・SQLite 確定（`commitDeliveryToDb`）・運用者明示確認（`operatorConfirmNotStarted`）・`stop_unknown` 後の `worker-show` 監視（`observeStopUnknown` / `monitorStopUnknown`）を分離した Shell 境界モデル（全 22 action・7 不変条件＋合成 `inv`、Veil 規則準拠で予約語 `invariant` 不使用）。
  - [shell_delivery_stop/shell_delivery_stop_tests.qnt](shell_delivery_stop/shell_delivery_stop_tests.qnt)：6 境界（16 正例シナリオ＋ガード遮断 `.fail()` 7 本＋`initInvTest` 計 24 本）。
  - [shell_delivery_stop/mutants/](shell_delivery_stop/mutants/)：7 不変条件の境界を 1 件ずつ破る負対照ミュータント 11 本（各ミュータントは `quint run` 違反検出＋決定論的反例 `counterexampleTest` を併設）。
  - [shell_delivery_stop/traces/](shell_delivery_stop/traces/)：[../../scripts/gen_shell_itf_corpus.py](../../scripts/gen_shell_itf_corpus.py) で実 `quint` CLI からバージョン非依存・決定的に生成した正例シナリオ ITF（`scenarios/*.itf.json`＋`*.steps.json`）、全 11 ミュータント反例 ITF（`mutants/*.itf.json`＋`*.steps.json`）、および全ファイルの SHA-256 を記録した `MANIFEST.json`。
  - [../../crates/worksteal-runtime/tests/shell_itf/main.rs](../../crates/worksteal-runtime/tests/shell_itf/main.rs)：既存の `ItfTrace`・`ItfState`・`ItfValue` と `mbt::actionTaken` / `mbt::nondetPicks`（および `.steps.json`）を再利用しつつ、`HarnessMirror` 依存の `TraceReplay`（`tests/mbt/`）とは分離した **Shell 専用 ITF リプレイドライバ**（実時間 `sleep` 0・モック Orca 同期点・模擬時計・実 SQLite 再オープン観測）。
- **実 Quint ITF と手書き入力の区別**：
  - **実 Quint 出力 ITF を直接再生する試験**（`scenarios.rs`）：正常系 16 シナリオ（`traces/scenarios/*.itf.json`＋`*.steps.json`）、負対照ミュータント 11 本（`traces/mutants/*.itf.json`＋`*.steps.json`）、および実ランタイム停止再確認欠落負対照 1 本（シナリオ 4 実 ITF＋同一停止条件で再確認のみを除去する `SkipStopRecheckAfterTaskList`）。
  - **不正入力検証用の最小手書き JSON を使うユニット試験**（`scenarios.rs`）：`unsupported_action_fails_replay`、`missing_expected_itf_field_fails_replay`、`duplicate_map_key_in_itf_fails_parsing`、`missing_observation_and_extra_generation_key_fail_comparison`、`reconcile_pending_commit_requires_explicit_marker_visible_pick` の 5 本のみ。

### 4.1 6 境界・11 負対照対応表（SRS・Gherkin・Quint 遷移・Shell ITF 観測点・負対照）

| # | シナリオ概要 | 確定 SRS / Gherkin ID | Quint 遷移・不変条件 | Shell ITF 観測点（モック Orca / 実 SQLite） | 負対照（実 Quint ミュータント反例 ITF / ランタイム変異） |
| --- | --- | --- | --- | --- | --- |
| 1 | 旧起動の成否不明なら保留、旧担当の生存確認後および確定前再起動の未照合中は新規起動・再割当しない | `REQ-WS-033` / `SC-035` | `seedUnknownOldLaunch` → `holdUnknownStart` → `reconcileOldRun` / `noNewGenBeforeReconcileOrWhileOldAliveInv` | 実 `OrcaCliAdapter::reconcile_worker`・`SqliteStore::acknowledge_orca_run` 照合の `old_run_knowledge`、`requests_by_gen[2] == 0`、`actual_starts_by_gen[2] == 0`、実 SQLite 未確定 | [mutant_unknown_as_not_started.qnt](shell_delivery_stop/mutants/mutant_unknown_as_not_started.qnt)・[mutant_reassign_unreconciled_restart.qnt](shell_delivery_stop/mutants/mutant_reassign_unreconciled_restart.qnt)（各反例 ITF を実ドライバへ再生し実ランタイム `RecoveryHeld`／不一致を検出） |
| 2 | 未起動または停止確認後に再割当可能→新世代で一度起動し確定。遅れた旧結果は現世代確定を変更しない | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-033` / `SC-012`, `SC-035` | `reconcileOldRun` → `allowReassign` → `beginTaskList(2)` → `requestStart(2)` → `resolveExternalStart(2)` → `commitDeliveryToDb(2)` → `deliverLateOldResult(1)` / `lateOldResultNeverOverwritesCurrentCommitInv` | `requests_by_gen[2] == 1`、`actual_starts_by_gen[2] == 1`、実 SQLite `db_committed_gen == Some(2)`・モック Orca 発行 `dispatch_id` 独立照合・再起動横断累計 `stale_epoch_rejections == 1` | [mutant_missing_gen_check.qnt](shell_delivery_stop/mutants/mutant_missing_gen_check.qnt)（反例 ITF を実ドライバへ再生し不一致検出） |
| 3 | DB 確定前後（外部結果判明前・判明後双方）の再起動で結果・配送識別子の整合を保つ（確定済み再要求 0、印不可視時は再送せず同一キーで照合を継続） | `REQ-WS-020`, `REQ-WS-033` / `SC-014`, `SC-035` | `restartBeforeDbCommit` / `restartAfterExternalOutcomeBeforeDbCommit` → `reconcilePendingCommit` → `commitDeliveryToDb` → `restartAfterDbCommit` / `restartCommitConsistencyInv` | `redelivery_before_commit_count == 0`（モック Orca 履歴から独立集計）、印不可視保留時の `outbox_entries.attempts` 差分 0、`redelivery_after_commit_count == 0`、実 SQLite 再オープン時の `dispatch_id`・`idempotency_key` 厳格照合 | [mutant_commit_restart_redelivery.qnt](shell_delivery_stop/mutants/mutant_commit_restart_redelivery.qnt)・[mutant_double_count_start_after_outcome_restart.qnt](shell_delivery_stop/mutants/mutant_double_count_start_after_outcome_restart.qnt)（各反例 ITF を実ドライバへ再生し不一致検出） |
| 4 | `task-list` 中の停止要求で `worker-start` を開始しない | `REQ-WS-033` / `SC-035` | `beginTaskList(1)` → `requestStop` → `abortBeforeWorkerStart` / `noStartAfterStopDuringTaskListInv` | モック Orca 模擬時計同期点（1 秒）停止、`unregistered_orca_requests == 0`、`requests_by_gen[1] == 0`、`actual_starts_by_gen[1] == 0`、実 SQLite 確定なし | [mutant_missing_stop_recheck.qnt](shell_delivery_stop/mutants/mutant_missing_stop_recheck.qnt)（反例 ITF 再生）＋実 `SyncDriver::drive_until` 停止再確認欠落（`SkipStopRecheckAfterTaskList`） |
| 5 | `worker-start` 開始後または外部結果判明後（DB 確定前）の停止要求では、既知結果ありなら SQLite 確定を必須とし、結果不明時のみ同一配送識別子の永続保持（印不可視時の保留・照合前再停止・再起動後の同一キー照合を含む）を許可する | `REQ-WS-033` / `SC-035` | `requestStop`（`PhaseWorkerStarting` / `PhaseStartOutcomeKnown` / `PhaseHeld`）→ (`resolveExternalStart` → `commitDeliveryToDb` → `finishStopAfterCommit` → `reopenDbAfterStop`) または (`finishStopPreservingUnconfirmed` → `restartFromStoppedUnconfirmed` → `reconcilePendingCommit(markerVisible)`) / `startedWorkPersistedOnStopInv` | 同一 `SyncDriver::drive_until` ラウンド内の FIFO＋`SyncPointOrcaPort::record_start` 同期点で `stop()` 発火・結果受信後 DB 確定前停止を観測（`calls == ["list", "start", "record"]`・`clock == 147`・`interrupted == true`・SQLite 再オープン照合）、および実 SQLite の `OrcaStartUnconfirmed` 永続保持・再停止・印不可視保留照合 | [mutant_stop_drops_commit.qnt](shell_delivery_stop/mutants/mutant_stop_drops_commit.qnt)（確定欠落）・[mutant_stop_discards_unconfirmed.qnt](shell_delivery_stop/mutants/mutant_stop_discards_unconfirmed.qnt)（未確定配送破棄）・[mutant_stop_known_outcome_keeps_key_only.qnt](shell_delivery_stop/mutants/mutant_stop_known_outcome_keeps_key_only.qnt)（既知結果をキー保持のみで破棄） |
| 6 | 一覧不在の自動照合は `KnowUnknown` 保留とし、運用者明示確認（`confirm-not-started`）のみ `KnowNotStarted` へ遷移。`stop_unknown` 後は `worker-stop` を再送せず `worker-show` 監視と 1 回通知のみ行う（Issue #73 案 1＋案 1a） | `REQ-WS-033` / `SC-035` | `operatorConfirmNotStarted`, `observeStopUnknown`, `monitorStopUnknown` / `noAutoNotStartedWithoutOperatorConfirmInv`, `noRepeatStopAfterStopUnknownInv` | 実 `SqliteStore::confirm_not_started`・`OrcaCliAdapter::reconcile_worker`、`stop_worker_calls_after_unknown == 0`、`stop_show_checks` | [mutant_auto_reconcile_not_started.qnt](shell_delivery_stop/mutants/mutant_auto_reconcile_not_started.qnt)・[mutant_repeat_stop_after_stop_unknown.qnt](shell_delivery_stop/mutants/mutant_repeat_stop_after_stop_unknown.qnt)（各反例 ITF を実ドライバへ再生し不一致検出） |

### 4.2 探索範囲・有限定数・実測結果・限界

- **有限定数と探索上限**：`GENS = Set(1, 2)`（2 世代）・1 タスク単位。
  - `quint test verification/quint/shell_delivery_stop/shell_delivery_stop_tests.qnt`：全 24 本通過（正例 16・ガード否定 `.fail()` 7・`initInvTest` 1）。
  - `quint run --max-steps=20 --max-samples=2000 --invariant=inv verification/quint/shell_delivery_stop/shell_delivery_stop.qnt`：`[ok] No violation found`（143ms）。
  - 負対照ミュータント全 11 本（`quint run --max-steps=15 --invariant=targetInv`）：11 / 11 `[violation]` 検出。
  - Apalache 有界記号検査（`--kind apalache`, `quint verify --max-steps=12 --invariant=inv`）：`The outcome is: NoError` / `[ok] No violation found`（120874ms、VC 12 件、遷移 22 本）。
  - Shell 専用 ITF リプレイ（`RUSTFLAGS="-D warnings" cargo test -p worksteal-runtime --test shell_itf --locked`）：36 / 36 通過（実 Quint ITF 16 正例＋11 ミュータント反例＋1 ランタイム負対照＋1 `LaunchedUnrecorded` ゲート再試行＋7 ユニット試験）。
- **探索範囲外の限界**：
  1. **有界ステップ・世代上限**：Apalache は最大 12 ステップ、モデルは 2 世代（`gen ∈ {1, 2}`）・1 タスクを上限とする。3 世代以上の多重再割当鎖や 13 ステップ超の長鎖はランダム探索（20 ステップ × 2000 サンプル）および Rust 結合試験で補完する。
  2. **複数タスク同時競合・OS 実プロセス境界**：複数タスク同時起動競合は `tests/shell/simultaneous_launches.rs`、実 OS シグナル・ソケット・ファイルシステム障害は `tests/shell/` および `crates/worksteal-cli/tests/e2e/` で補完し、実 Orca / 実 GitHub ネットワーク境界はモデル外（TCB）とする。
- **共通検証要件（`REQ-WS-029`）**：未対応アクション、必須期待値（ITF 変数・重複マップキー含む）・必須観測値（モック Orca／実 SQLite・未登録起動要求・未対応確定行）の欠落、および期待値と実測値の差はいずれもリプレイ失敗とする。Orca Bot 運用上の ITF 再生成は `python3 -B scripts/gen_shell_itf_corpus.py`、差分検査は `--check` で行う。
