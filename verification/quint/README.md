# `worksteal` clean-room Quint 形式仕様（`verification/quint/`）

本ディレクトリは、[docs/spec/srs.md](../../docs/spec/srs.md)（`REQ-WS-001`〜`REQ-WS-037`）および [features/](../../features/)（`SC-001`〜`SC-043`）**のみ**を入力として構築した、clean-room 方式の Quint 形式仕様・受け入れテスト・ミュータント仕様群である。

- **仕様汚染防止（clean-room 原則）**：Rust 実装および実装設計文書を参照せず、要求仕様書と Gherkin シナリオのみから状態・遷移・不変条件・時相性質を導出した。
- **Veil 予約語衝突回避**：将来の Veil 変換との互換性のため、全 `.qnt` ファイルにおいて識別子名 `invariant` を一切使用せず、`inv` および `*Inv` を使用する。

## 1. ファイル構成

| ファイル | 役割 |
| --- | --- |
| [worksteal.qnt](worksteal.qnt) | 本体形式仕様（型・有限定数・純粋判定関数・状態変数・全 29 action・12 不変条件＋合成 `inv`・2 時相性質） |
| [worksteal_tests.qnt](worksteal_tests.qnt) | Gherkin シナリオ（`SC-001`〜`SC-043`）由来の決定論的 `run *Test` 34 本および全 action 到達性検証 |
| [mutants/](mutants/) | 主要不変条件を 1 件ずつ意図的に破るミュータント仕様 10 本 |
| [../lean-veil/README.md](../lean-veil/README.md) | 仕様側 Lean 4（Veil）の隔離環境構成と 12/07 表記規則 |

---

## 2. 空虚仕様防止 4 条件の実測証跡

### 条件 1：ミュータント仕様での不変条件違反（`[violation]`）検出

`.github/workflows/ci.yml` の `quint-check` と同一ロジック（`quint run --max-samples=200 --invariant=targetInv <mutant>`）により、10 本すべてのミュータント仕様で 100% `[violation]` を検出した。

| ミュータント仕様 | 破壊対象不変条件 | 意図的に混入した欠陥 | 実測結果 |
| --- | --- | --- | --- |
| [mutant_double_assignment.qnt](mutants/mutant_double_assignment.qnt) | `noDoubleAssignmentInv` | `Assigned` 済みタスクの二重割当を許可 | `[violation]`（43ms） |
| [mutant_repo_worker_cap.qnt](mutants/mutant_repo_worker_cap.qnt) | `repoWorkerCapInv` | `Busy` 数を下回る `max_workers` 縮小 `reload` を許可 | `[violation]`（57ms） |
| [mutant_stale_epoch.qnt](mutants/mutant_stale_epoch.qnt) | `staleEpochRejectedInv` | 旧 `epoch` による完了報告を受理 | `[violation]`（44ms） |
| [mutant_blocked_assigned.qnt](mutants/mutant_blocked_assigned.qnt) | `blockedNeverAssignedInv` | 未解決外部依存を持つ `Blocked` タスクを割当 | `[violation]`（62ms） |
| [mutant_poison_pill.qnt](mutants/mutant_poison_pill.qnt) | `poisonPillEscalatedInv` | `attempts >= max_attempts` 到達後も `Queued` へ戻す | `[violation]`（45ms） |
| [mutant_issue_disjointness.qnt](mutants/mutant_issue_disjointness.qnt) | `issueDisjointnessInv` | アクティブタスク間の `linked_issues` 重複登録を許可 | `[violation]`（49ms） |
| [mutant_pr_uniqueness.qnt](mutants/mutant_pr_uniqueness.qnt) | `prUniquenessInv` | アクティブタスク間の同一 `pr_number` 紐付けを許可 | `[violation]`（56ms） |
| [mutant_restricted_action.qnt](mutants/mutant_restricted_action.qnt) | `noRestrictedAutoActionInv` | 禁止操作 `ForcePush` を `Escalated` にせず自動実行 | `[violation]`（49ms） |
| [mutant_unpushed_diff_loss.qnt](mutants/mutant_unpushed_diff_loss.qnt) | `noUnpushedDiffLossInv` | 未 push 差分残存時に新規 worktree を作成し差分黙殺 | `[violation]`（43ms） |
| [mutant_merge_queue_release.qnt](mutants/mutant_merge_queue_release.qnt) | `mergeQueueAndTerminalReleaseInv` | `InMergeQueue` 遷移時にワーカーリースを未解放のまま残す | `[violation]`（49ms） |

### 条件 2：全 action の到達可能性および Gherkin シナリオ再生

- `quint test verification/quint/worksteal_tests.qnt` により **34 / 34 テスト全件通過（3127ms）** を確認済み。
- 以下の全 29 action がテストシナリオ上で到達・発火することを確認済み：
  - タスク登録・同期・優先度・除外：`enqueueTask`, `syncGitHubCloseIssue`, `setTaskExcluded`, `reprioritizeTask`, `promoteStalePr`, `pushToLocalDeque`
  - 割当・スティーリング・ドライラン・PR 紐付け・作業ツリー：`assignTask`, `dryRunEvaluate`, `stealTask`, `attachPr`, `updateWorktreeState`
  - 複合ハートビート・タイムアウト・バックオフ：`heartbeatExtend`, `heartbeatObserveIdle`, `heartbeatFastFail`, `heartbeatExpireLease`, `cooldownExpire`
  - フェンシング・観測・閉じ漏れ・禁止操作・手動解決：`reportComplete`, `verifyPushGate`, `observeGitHub`（4 種別＋重複／遅延／順序逆転／古い GraphQL スナップショット無視）, `checkIssueCloseGrace`, `requestRestrictedAction`（禁止 5 領域すべて）, `manualResolveEscalated`（完了／復帰双方）
  - 運用安全網・復元・時刻進行：`setGlobalPause`, `setRepoPause`, `setDryRun`, `reloadRepoConfig`（正常・スキーマ不正・枠縮小拒否）, `updateHostResources`, `recoverWorker`, `daemonRestart`, `advanceTime`

### 条件 3：状態変数・action・不変条件と要件・シナリオ・将来実装抽象責務の対応表

#### 3.1 状態変数と将来実装の抽象責務

| Quint 状態変数 | 抽象モデル上の意味 | 将来実装（Functional Core / Shell）の抽象責務 |
| --- | --- | --- |
| `tasks: TaskKey -> Task` | ULID サロゲートキーで一意管理されるタスク台帳（`linked_issues`, `parent_issue`, `pr_number`, 優先度, リース, 試行回数, 作業ツリー状態） | ドメイン集約（タスク台帳・依存/排他性検証）および SQLite WAL 永続テーブル |
| `workers: WorkerId -> Worker` | リポジトリ単位に隔離されたワーカー状態（`Idle`/`Busy`/`Faulted`、`local_deque`、`interrupted_epochs`） | リポジトリ別ワーカープール管理および Orca ワーカー制御アダプタ |
| `repo_configs: RepoId -> RepoConfig` | リポジトリ別設定（`max_workers`, `paused`, `unpushed_diff_policy`, ハートビート／猶予／リトライ上限） | `worksteal.yaml` 検証済み設定値および原子的 `reload` 管理 |
| `global_paused`, `dry_run` | デーモン全体一時停止フラグおよび副作用ゼロ評価モード | CLI / デーモン運用安全網フラグ |
| `host_res: HostResources` | `kern.num_files`（permille）・同時 Lean ビルド数・同時 Apalache 実行数 | macOS `sysctl` / `heavy-queue status` ホスト資源監視境界 |
| `github: GitHubState` | GitHub 一次真実（`closed_issues`, `bug_issues`, `issue_blocked_by` DAG） | GitHub GraphQL ポーリングおよびローカル Webhook 正規化層 |
| `next_epoch: Epoch` | 単調増加フェンシング世代カウンタ | SQLite WAL 原子永続化される世代トークン発行器 |
| `now: Time` | 抽象秒カウンタ | 決定論的クロック注入 |
| `metrics: MetricsAndSafety` | 拒否回数・通知回数・Webhook 重複排除・安全違反カウンタ | Prometheus `/metrics` 計数および担当中将通知エフェクト |

#### 3.2 不変条件 12 件と要件・シナリオ対応

| 不変条件名（`worksteal.qnt`） | 検証する性質 | 対応 SRS 要求 | 対応 Gherkin シナリオ |
| --- | --- | --- | --- |
| `noDoubleAssignmentInv` | 二重割当 0・タスクとワーカーのリース全単射・リポジトリ隔離 | `REQ-WS-005`, `REQ-WS-014` | `SC-011`, `SC-028` |
| `repoWorkerCapInv` | リポジトリ別 `Busy <= max_workers`（縮小 `reload` 拒否含む） | `REQ-WS-006`, `REQ-WS-032` | `SC-002`, `SC-028`, `SC-036` |
| `staleEpochRejectedInv` | 旧 `epoch`・非割当状態での完了報告・更新・push 入口の無条件拒否 | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-033` | `SC-012`, `SC-013`, `SC-035` |
| `blockedNeverAssignedInv` | 未解決外部 `blocked_by_issues` を持つタスクの不着手 | `REQ-WS-008`, `REQ-WS-035` | `SC-003`, `SC-038` |
| `poisonPillEscalatedInv` | 連続失敗・スティール上限到達時は必ず `Escalated`、超過で再割当不可 | `REQ-WS-024`, `REQ-WS-026` | `SC-019` |
| `issueDisjointnessInv` | アクティブ（未完了）タスク間の `linked_issues` 排他性 | `REQ-WS-034` | `SC-037`, `SC-040` |
| `prUniquenessInv` | アクティブ（未完了）タスク間の `Some(pr_number)` 一意性 | `REQ-WS-034` | `SC-037`, `SC-041` |
| `noRestrictedAutoActionInv` | 禁止操作 5 領域の自動実行 0（無条件 `Escalated`） | `REQ-WS-004`, `REQ-WS-025` | `SC-020`, `SC-021` |
| `noUnpushedDiffLossInv` | 未 push ローカル差分残存時の新規 worktree 作成・差分黙殺 0 | `REQ-WS-023` | `SC-017`, `SC-018` |
| `taskKeyUniqueInv` | サロゲートキー `TaskKey` の一意性および重複投入拒否 | `REQ-WS-034` | `SC-037` |
| `mergeQueueAndTerminalReleaseInv` | `InMergeQueue` / `AwaitingIssueClose` / `Completed` / `Escalated` のリース非保持 | `REQ-WS-012`, `REQ-WS-037` | `SC-005`, `SC-042`, `SC-043` |
| `safetyRailInv` | `--dry-run`・`pause`・ホスト資源上限超過時の新規割当・外部副作用 0 | `REQ-WS-002`, `REQ-WS-003`, `REQ-WS-007` | `SC-026`, `SC-027`, `SC-029` |

#### 3.3 要求・シナリオ別検証境界の整理

- **Quint 仕様で直接再生・検査済み**：`SC-001`〜`SC-021`, `SC-025`〜`SC-032`, `SC-035`〜`SC-043`（`REQ-WS-001`〜`026`, `REQ-WS-028`, `REQ-WS-032`〜`037`）。
- **Imperative Shell / PBT / AST リンタ境界で検証（Quint モデル外）**：
  - `SC-022`, `SC-023`, `SC-024`（`REQ-WS-031`）：起動時 YAML 構文・未知キー・型・`forbidden_models` グロブ照合の境界検証（PBT 対象）。
  - `SC-033`（`REQ-WS-027`, `REQ-WS-029`）：Rust Functional Core の Lean 4 7 定理および `worksteal-lint`（`syn` AST リンタ）・ITF 1:1 MBT リプレイ。
  - `SC-034`（`REQ-WS-030`）：HTTP `GET /metrics` 公開およびトークン非露出ログ検査。

---

## 3. 探索範囲・有限定数・弱公正性前提・実測結果・限界（条件 4）

### 3.1 モデル定数と探索上限

| パラメータ | 値 | 備考 |
| --- | --- | --- |
| `REPOS` | `Set(1, 2)`（2 リポジトリ） | Repo 1：`max_workers=2`（Workers 1, 2）、Repo 2：`max_workers=1`（Worker 3） |
| `WORKERS` | `Set(1, 2, 3)`（3 ワーカー） | リポジトリ隔離と枠上限・スティーリングを同時検証可能な最小構成 |
| `TASK_KEYS` | `Set(1, 2, 3, 4)`（最大 4 タスク） | 4 段階優先度・複数 Issue 集約・重複拒否を網羅 |
| `ISSUES` | `Set(1, 2, 3, 4, 5, 6)`（6 Issue） | 初期 DAG：`3` が `1` に依存、`4` が `1, 2` に依存、`2, 5` が `bug_issues` |
| `PRS` | `Set(1, 2, 3, 4)`（4 PR） | PR 一意性・マージキュー往復を検証 |
| `MAX_KERN_NUM_FILES_PERMILLE` | `500` | ホスト上限 0.50 |
| `MAX_CONCURRENT_LEAN_BUILDS` / `APALACHE` | `1` / `1` | 同時実行上限 |
| デフォルト閾値 | `900s` / `120s` / `3600s` / `max_attempts=3` / `120s` | SRS 規定値に一致 |

### 3.2 結果整合（Liveness / 時相性質）と弱公正性前提

[worksteal.qnt](worksteal.qnt) 末尾に以下の 2 つの時相性質を定義した。

1. `noExecutableTaskLostTemporal`：すべての実行可能タスク（`Queued` かつ外部未解決依存 0 かつ除外フラグ偽かつ `attempts < max_attempts`）が、最終的に `Assigned`・`Completed`・`Escalated`・除外のいずれかへ到達すること。
2. `awaitingIssueCloseResolvesTemporal`：すべての `AwaitingIssueClose` タスクが、最終的に `Completed` または閉じ漏れ警告発行済み（`issue_close_warned`）へ到達すること。

**弱公正性前提（Weak Fairness Assumptions）**：
- `assignTask` / `stealTask`（スケジューラ評価）、`observeGitHub` / `syncGitHubCloseIssue`（定期 GraphQL リコンシリエーション）、`checkIssueCloseGrace`、および `advanceTime` に弱公正性を仮定する。
- `global_paused` および各リポジトリの `paused` が永続滞留しないこと、および `host_res` が上限超過状態に永続滞留せず有限時間で回復することを仮定する。

### 3.3 実測結果一覧

| 検証手段 | 実行コマンド（抜粋） | 実測結果 | 対象・探索範囲 |
| --- | --- | --- | --- |
| Quint 型検査 | `quint typecheck verification/quint/**/*.qnt` | 全 12 ファイル通過（エラー・警告 0） | 本体 1＋テスト 1＋ミュータント 10 |
| Quint 決定論テスト | `quint test verification/quint/worksteal_tests.qnt` | 34 / 34 通過（3127ms） | Gherkin シナリオ再生＋全 29 action 到達 |
| ミュータント検査 | `quint run --max-samples=200 --invariant=targetInv <mutant>` | 10 / 10 `[violation]` 検出（43〜62ms） | 主要不変条件 10 種の負対照 |
| ランダムシミュレーション | `quint run --max-samples=1000 --max-steps=30 --invariant=inv verification/quint/worksteal.qnt` | `[ok] No violation found`（228ms, 4386 traces/s） | 1000 サンプル × 30 ステップ、全 12 不変条件 |
| Apalache 記号モデル検査 | `heavy-queue run --kind apalache -- quint verify --backend=apalache --max-steps=4 --invariant=inv verification/quint/worksteal.qnt` | `The outcome is: NoError` / `[ok] No violation found`（1964780ms, VC 19 件, 遷移 48 本） | `worksteal.qnt` 全 12 不変条件・4 ステップ有界記号探索 |
| TLC 明示状態検査 | `heavy-queue run --kind apalache -- timeout 45 quint verify --backend=tlc --max-steps=2 --invariant=inv verification/quint/worksteal.qnt` | TLA+ 変換・SANY 構文/意味解析通過・TLC2 v2.19 起動確認済み（45s 打ち切り内ではエラー/違反 0、無界 `now`/`next_epoch` と広い `nondet` 直積により明示 BFS 未完了） | 明示状態 BFS 疎通確認（限界は 3.4 節に明記） |
| Veil（仕様側 Lean） | ローカル `quint 0.32.0` 確認 | 未実行（`quint 0.32.0` は `--backend=apalache\|tlc` のみで `--backend=veil` 未搭載）。[../lean-veil/README.md](../lean-veil/README.md) に隔離環境・12/07 表記規則・`heavy-queue --kind lean` 規約を整備済み | 対象は Quint 仕様自体（実装証明ではない） |

### 3.4 探索範囲外の限界

1. **有界ステップ・有限ドメインの限界**：Apalache の `--max-steps=4` および有限定数（2 リポジトリ・3 ワーカー・4 タスク・6 Issue・4 PR）を超える長大な遷移列や大規模スケーリングでの挙動は有界探索の対象外であり、ランダムシミュレーション（30 ステップ × 1000 サンプル）および後続段の Lean 4（Aeneas）無界定理証明・ITF MBT リプレイで補完する。
2. **無界時刻・無界エポックと明示状態空間**：`now` および `next_epoch` は単調増加するため、TLC の明示状態 BFS で全状態網羅・時相性質（`noExecutableTaskLostTemporal` 等）を完全検査するには、状態制約（`now` / `next_epoch` 上限）または縮小インスタンスと弱公正性指定を別途与える必要がある。
3. **外部境界・TCB**：ネットワーク I/O、GitHub API 実仕様、Orca CLI 実プロセス、ファイルシステム障害、および `git push --no-verify` によるローカル `pre-push` フック迂回はモデル境界外である。
