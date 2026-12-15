# ソフトウェア要求仕様書（SRS）：`worksteal`

> 言語: [English](srs.md) | **日本語**

- 規格準拠：ISO/IEC/IEEE 29148-2018
- 要求記述記法：EARS（Easy Approach to Requirements Syntax）5 定型
- 対象リポジトリ：`https://github.com/ideo-plus/worksteal`
- 関連 Issue：`https://github.com/ideo-plus/worksteal/issues/2`, `https://github.com/ideo-plus/worksteal/issues/9`（親 Issue：`https://github.com/ideo-plus/worksteal/issues/1`）
- 対象フェーズ：段 0（設計・要求確定）

---

## 1. 目的と適用範囲

### 1.1 目的

本文書は、Orca マルチエージェント開発基盤および GitHub Merge Queue 上で稼働するワークスティーリング型タスクディスパッチャ兼ワーカープール調停システム `worksteal` の機能要求、外部インターフェース要求、非機能要求、制約、および検証計画を定義する。

本文書は、段 1 以降の Quint 形式仕様、Rust 実装（Functional Core / Imperative Shell）、Lean 4 定理証明、モデルベーステスト（MBT）、およびプロパティベーステスト（PBT）の一次要求正本である英語版（[srs.md](srs.md)）の日本語訳である。両版に差異がある場合は、英語正本（[srs.md](srs.md)）を優先する。

### 1.2 適用範囲

`worksteal` は macOS 上で `launchd` 常駐デーモンおよび CLI として動作し、複数リポジトリの GitHub Issue・Open PR・Merge Queue を監視して Orca ワーカーへの決定論的なタスク割当、マージキュー投入時のワーカー解放、脱落 PR および停止ワーカー残タスクの責務移譲スティーリング、複合ハートビートによる異常検知、フェンシングトークンによるスプリットブレイン防止、およびポイズンピル検知と担当 Orca Bot へのエスカレーションを行う。

要件分解、Issue 起票、設計承認、CI 経路変更承認、およびエスカレーション後の例外判断は `worksteal` の適用範囲外とし、担当 Orca Bot（LLM）およびオーナーの責務とする。

### 1.3 関連文書

- Gherkin 受け入れシナリオ：
  - [features/01_scheduling_and_merge_queue.feature](../../features/01_scheduling_and_merge_queue.feature)
  - [features/02_heartbeat_and_fencing.feature](../../features/02_heartbeat_and_fencing.feature)
  - [features/03_worktree_and_escalation.feature](../../features/03_worktree_and_escalation.feature)
  - [features/04_config_and_operations.feature](../../features/04_config_and_operations.feature)
- ドメインモデルおよびクレート境界設計：[docs/design/domain-and-crates.md](../design/domain-and-crates.md)
- YAML 設定ファイルスキーマ仕様：[docs/design/config-schema.md](../design/config-schema.md)

---

## 2. 用語定義

| 用語 | 定義 |
| --- | --- |
| `worksteal` | 本システム。`launchd` 常駐デーモンと管理用 CLI から成るワークスティーリング型タスクディスパッチャ。 |
| Functional Core | I/O、ロック、内部可変性、`unsafe`、浮動小数点を持たない純粋 Rust ドメイン層（`worksteal-domain`）。Charon / Aeneas を介して Lean 4 で定理証明する。 |
| Imperative Shell | ネットワーク、CLI、SQLite WAL、外部プロセス呼び出しなどの副作用を担う実行層（`worksteal-runtime`、`worksteal-cli`）。 |
| リポジトリプール（`RepoPool`） | リポジトリ単位で隔離されたワーカープール、スティーリング範囲、スロット上限、および許可モデルの境界。 |
| タスク（`Task` / ULID・`TaskKey`） | サロゲートキーとして ULID（Shell・SQLite・CLI・ログの外部表現は 26 文字 Crockford Base32、Functional Core 内部表現は 128 bit 純粋整数構造体 `TaskKey { hi: u64, lo: u64 }`）で一意管理される作業単位。重複なし昇順の `linked_issues`（0 件以上）、任意の `parent_issue`、および最大 1 件の `pr_number`（1 タスク＝0..1 PR）を保持する。 |
| ローカル deque（`LocalDeque`） | 各ワーカーが固有に保持するタスクキュー。自身が作成した PR がマージキューへ入るまでの追撃修正、レビュー対応、派生子タスクを保持する。 |
| グローバル優先キュー（`GlobalPriorityQueue`） | リポジトリプール内で共有する 4 段階優先度付きタスクキュー。 |
| 複合ハートビート | ワーカー自己報告に依存せず、Orca 状態、作業ツリー内プロセス、および最終活動時刻を組み合わせて生存とリース延長を判定する仕組み。 |
| fast-fail | クォータ上限（429 / `paused`）やプロセス異常終了を検知した際に、無活動タイムアウトを待たず即座にワーカー停止と判定する動作。 |
| フェンシングトークン（`epoch`） | タスク割当およびスティーリングごとに単調増加する正整数世代番号（`FencingEpoch`）。旧ワーカーからの遅延書き込みや報告を拒否するために用いる。 |
| スティーリング（責務移譲） | マージキューから脱落・エラーとなった PR、または停止・リース失効したワーカーのローカル deque 残タスクを、同一リポジトリプール内の空きワーカーへ移譲してリカバリする動作。 |
| ポイズンピル | 同一タスクまたは PR が連続失敗または連続スティールの規定上限に到達し、自動再試行を続けても収束しない異常状態。 |
| `Escalated` | 自動処理の対象外または上限超過により、`worksteal` が自動介入を停止して担当 Orca Bot へ原因サマリ付きで通知した状態。 |
| 担当 Orca Bot | リポジトリの判断・例外対応・承認申請を担う Orca Bot（例：`worksteal-bot`）。 |
| TCB（Trusted Computing Base） | 形式検証の正しさを保証するために正しく動作すると前提せざるを得ない最小限の公理、ツールチェイン、コンパイラ、OS、ハードウェアの範囲。 |

---

## 3. ステークホルダーとシステム境界

### 3.1 ステークホルダー

| ステークホルダー | 役割と関心事 |
| --- | --- |
| オーナー | 全体要件（Q1〜Q12）の決定権者。破壊的操作の防止、ホスト資源保護、禁止モデル抑止、および承認境界の遵守を求める。 |
| 担当 Orca Bot（LLM） | リポジトリ単位の運用責任者。定常フローを `worksteal` に委ね、要件分解・設計承認・`Escalated` 事案の判断に専念する。 |
| Orca ワーカー | 実際のコーディング・検証・PR 作成を実行するエージェント。重複割当や作業差分消失なくタスクを受け取る。 |
| レビュアー・保守者 | SRS、Gherkin、Quint、Lean 4、MBT/PBT のトレーサビリティと機械検証ゲートにより品質を監査する。 |

### 3.2 システム境界

```mermaid
flowchart LR
    GH["GitHub (Issues, PRs, Merge Queue)"] -->|GraphQL polling| Runtime["worksteal-runtime (Imperative Shell)"]
    OrcaHook["Orca GitHub Event Forwarder"] -->|Local Webhook 127.0.0.1| Runtime
    CLI["worksteal-cli / Operator"] -->|enqueue, exclude, reprioritize, pause, resume, reload| Runtime
    YAML["worksteal.yaml"] -->|Startup / Reload Schema Check| Runtime
    Runtime -->|Pure Command| Core["worksteal-domain (Functional Core)"]
    Core -->|Pure State + DomainEffect| Runtime
    Runtime -->|Read / Write Single Writer| SQLite["SQLite WAL Store"]
    Runtime -->|Worker Control & Status| Orca["Orca CLI"]
    Runtime -->|Worktree Diff & Checkout| Git["Git Worktree"]
    Runtime -->|Host Budget Check| Host["macOS sysctl / lsof"]
    Runtime -->|Escalated Summary| Bot["Orca Bot"]
    Runtime -->|/metrics| Prom["Prometheus / vega-nas"]
```

---

## 4. 機能要求（EARS 5 定型）

すべての個別要求は、EARS の 5 定型のいずれかで記述する。

- **Ubiquitous**：システムが常時満たすべき要求（`システムは ... しなければならない`）。
- **Event-driven**：特定のトリガイベント発生時の要求（`... が発生したとき、システムは ... しなければならない`）。
- **State-driven**：特定の状態が継続している間の要求（`... の状態にある間、システムは ... しなければならない`）。
- **Unwanted behavior**：異常・禁止条件に対する防御要求（`もし ... が発生した場合、システムは ... しなければならない`）。
- **Optional feature**：設定により有効化される機能の要求（`... が有効な場合、システムは ... しなければならない`）。

### 4.1 動作形態・安全網（Q1）

#### REQ-WS-001：`launchd` 常駐デーモンおよび CLI による自動オーケストレーション
- **EARS 区分**：Ubiquitous
- **性質区分**：安全性
- **検証手段**：MBT, AST リンタ
- **根拠要件**：Q1
- **受け入れシナリオ**：`SC-001`
- **要求文**：システムは `launchd` 常駐デーモンおよび CLI として稼働し、通常運転中は設定されたリポジトリ群に対する Orca ワーカーの自動割当、再開指示、およびマージキュー脱落リカバリを決定論的に実行しなければならない。

#### REQ-WS-002：`--dry-run` モードでの副作用ゼロ保証
- **EARS 区分**：State-driven
- **性質区分**：安全性
- **検証手段**：MBT, PBT
- **根拠要件**：Q1
- **受け入れシナリオ**：`SC-026`, `SC-047`
- **要求文**：`--dry-run` が有効な状態にある間、システムは割当・スティーリング・エスカレーションの判定結果（`DomainEffect` 一覧）を構造化出力するのみとし、Orca ワーカー操作、Git 作業ツリー変更、GitHub 更新、および永続状態変更の副作用を一切実行してはならない。`--dry-run` は外部の状態（GitHub・ホスト資源・Orca）を読まない。1 回のスケジューリングの巡回で出力する予定は、割当とスティーリングを合わせて、リポジトリごとに高々 1 件とする。状態 DB のファイルが存在しないとき、システムは DB を作らずに空の初期状態から評価しなければならない。

#### REQ-WS-003：即時 `pause` および `resume`
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q1
- **受け入れシナリオ**：`SC-027`
- **要求文**：運用者または担当 Orca Bot から `worksteal pause`（全体または対象リポジトリ指定）を受け取ったとき、システムは即座に新規タスク割当、スティーリング起動、および自動再開を停止し、`worksteal resume` を受け取ったときに停止前の整合状態を維持したまま自動運転を再開しなければならない。

#### REQ-WS-004：破壊的操作の不実行
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q1, Q9
- **受け入れシナリオ**：`SC-020`, `SC-021`
- **要求文**：もしタスクまたはリカバリ手順が未保存差分の破棄、`git push --force`、ブランチ削除による履歴破壊（`RestrictedAction::ForcePush` 領域に包含）、またはブランチ保護の解除を伴う場合、システムはその操作を一切実行してはならず、対象タスクを `Escalated` へ遷移させなければならない。

#### REQ-WS-038：副作用の無い観測モード
- **EARS 区分**：State-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT, PBT（性質：任意の観測の列に対して、発行済みのフェンシング `epoch` の計数が変わらず、新しく `Assigned` になるタスクが無い）
- **根拠要件**：Q1
- **受け入れシナリオ**：`SC-048`
- **要求文**：観測モードが有効な状態にある間、システムは `--dry-run` と同じ状態遷移の規則に従い、外部の状態を読むことだけを違いとしなければならない。システムは GitHub の状態・ホスト資源・Orca ワーカーの状態を読み、観測の結果（持ち主の無い開いた Issue からの新しいタスク、PR・ラベル・クローズの観測）をメモリ上の状態に取り込み、制御ソケットの `status` と `/metrics` に応答し、割当とスティーリングの予定された判定を構造化出力しなければならない。フェンシングの `epoch` を発行する判定と、それに付随するエスカレーションは、メモリ上の状態を変えてはならない（観測モードの間に新しく `Assigned` になるタスクも、新しく発行されるリースも無い）。取り込んだ遷移（試行上限での失効・即時失敗、制限付き操作の要求）による `Escalated` への遷移はメモリ上の状態に反映する。Issue クローズの猶予の超過は、`REQ-WS-037` のとおりタスクを `AwaitingIssueClose` のまま保つ。取り込んだ遷移が生む担当の Orca Bot への通知（閉じ漏れの警告を含む）は、予定された操作として出力するだけとし、送ってはならない。システムは Orca ワーカーの起動・停止・通知、Git 作業ツリーの変更、GitHub の更新、状態 DB の内容（主ファイルと WAL のフレーム）の変更を一切行ってはならず、DB のファイルが存在しないときは DB を作らずに空の初期状態から始めなければならない。

### 4.2 マルチリポジトリ分離とグローバル資源上限（Q2）

#### REQ-WS-005：1 デーモンによる複数リポジトリ管理とプール分離
- **EARS 区分**：Ubiquitous
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q2
- **受け入れシナリオ**：`SC-028`
- **要求文**：システムは 1 デーモンで複数の `RepoPool` を同時管理し、ワーカープール、スティーリング範囲、スロット上限、および許可モデル制約をリポジトリ単位で完全に分離し、あるリポジトリのワーカーが別リポジトリのタスクをスティールすることを禁止しなければならない。

#### REQ-WS-006：リポジトリ別ワーカー枠上限の厳守
- **EARS 区分**：Ubiquitous
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q2
- **受け入れシナリオ**：`SC-002`, `SC-028`, `SC-036`
- **要求文**：システムは各 `RepoPool` において、稼働中の割当済みワーカー数（既存エージェント種別の合算）が当該リポジトリの `max_workers` を超えないことを常に保証しなければならず、設定再読込（`worksteal reload`）においても現行 `Busy` ワーカー数を下回る `max_workers` 縮小を拒否しなければならない。

#### REQ-WS-007：グローバルホスト資源上限の横断適用
- **EARS 区分**：State-driven
- **性質区分**：安全性
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q2
- **受け入れシナリオ**：`SC-029`
- **要求文**：ホスト全体の `kern.num_files` 使用率が `global_limits.max_kern_num_files_ratio` 以上である状態にある間、システムは全リポジトリ横断で新規タスク割当および新規ワーカー起動を抑止しなければならない。
- **改訂の理由**：2026-12-15 に heavy-queue を引退し、重い検査を GitHub ホストの CI へ移した。同時 Lean ビルド数と同時 Apalache 実行数は heavy-queue だけが数えていたので、ホスト資源上限を `kern.num_files` だけにした（オーナー決定による Q2 の改訂）。

### 4.3 タスク正本とハイブリッド操作（Q3）

#### REQ-WS-008：GitHub 一次真実同期と DAG 依存解決
- **EARS 区分**：Event-driven
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q3
- **受け入れシナリオ**：`SC-001`, `SC-003`, `SC-038`
- **要求文**：GitHub の Issue、ラベル、sub-issue、`blocked by` 関係、Open PR、および Merge Queue 状態を取得したとき、システムはこれらを一次真実として `RepoPool` へ同期し、通常の単独 Issue は ULID サロゲートキー（Core 表現 `TaskKey { hi: u64, lo: u64 }`）と 1 要素の `linked_issues = [n]` を持つタスクとして扱い、未完了の外部 `blocked by` 依存（`blocked_by_issues`）が 1 件以上残るタスクを `Blocked` 状態に保ち、依存がすべて完了するまで割当対象外としなければならない。

#### REQ-WS-009：ローカル明示操作のハイブリッド合成
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q3
- **受け入れシナリオ**：`SC-030`, `SC-037`
- **要求文**：担当 Orca Bot またはオーナーから `worksteal enqueue`（複数 Issue を 1 タスクへ束ねる投入例 `worksteal enqueue --repo <repo> --issues 101,102 [--parent-issue 100]`、および Issue 紐付けなしのローカル投入を含む）、`worksteal exclude`（一時除外）、または `worksteal reprioritize`（優先度上書き）を受け取ったとき、システムは GitHub 同期結果を破壊せずにローカル上書き層として合成し、一時除外はタスクの主状態（`InMergeQueue`・`Escalated` 等）を破壊しない直交フラグ（`excluded_locally` / `excluded_by_label`）として保持して解除時に元状態へ復帰させ、上書きされた優先度を即時反映しなければならない。

### 4.4 PR / Merge Queue 二段観測と冪等収束（Q4）

#### REQ-WS-010：Webhook と定期 GraphQL ポーリングの同一冪等遷移関数への集約
- **EARS 区分**：Event-driven
- **性質区分**：結果整合
- **検証手段**：Quint, MBT, PBT
- **根拠要件**：Q4
- **受け入れシナリオ**：`SC-031`, `SC-032`, `SC-046`
- **要求文**：既存 Orca GitHub イベント連携からローカル Webhook 受信口（`127.0.0.1`）へ転送されたイベント、または定期 GraphQL ポーリングによるリコンシリエーション結果を受信したとき、システムは双方を共通観測型 `GitHubObservation` へ正規化して同一の冪等な状態遷移関数へ入力し、`fetch_started_at < last_webhook_observed_at` となる古い GraphQL スナップショットの無視、重複・遅延・順序逆転・`webhook_dedup` TTL 経過後の遅延再送の無害吸収、および Webhook 欠損時の自動修復により正しい最新状態へ収束させなければならない。
- **再取得を要する受信**：システムは重複印と配送ごとの対象付き再取得義務を同一取引で確定し、再起動後も未完了分を回収しなければならない。取得応答で完了できるのは発行時に対応付けた義務だけとし、観測適用と完了を同一取引で確定する。古い応答を棄却した場合は、同じ対象すべてに必要な鮮度以上の観測が適用済みと確認できるまで保持する。取得中に届いた新しい義務は旧応答では完了させない。各 Issue の開閉・鮮度・所属を永続化し、一部の対象を反映できない場合にも他の対象を処理する。PR のない担当中タスクは、所属 Issue の一部または全件の閉鎖後も明示の完了報告まで担当とリースを保持する。

### 4.5 ForkJoinPool 2 層キューとスティーリング（Q5）

#### REQ-WS-011：2 層キュー構成と 4 段階優先順位
- **EARS 区分**：Ubiquitous
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q5
- **受け入れシナリオ**：`SC-001`, `SC-004`, `SC-039`
- **要求文**：システムは各ワーカーに固有の `LocalDeque`（自身が作成した PR がマージキューに入るまでの追撃修正・レビュー対応・派生子タスクを保持）と、リポジトリ内で共有する `GlobalPriorityQueue` を備え、滞留時間が `stale_pr_threshold_sec`（既定 3600 秒）を超過した未解決 PR を `StalePrRecovery` へ昇格させつつ、空きワーカーに対しては `GlobalPriorityQueue` の最高優先度 `MergeQueueRecovery` を最優先し、それ以外の通常選択では自身の `LocalDeque`、次いで `GlobalPriorityQueue` の「① マージキュー脱落リカバリ（`MergeQueueRecovery`）→ ② 1 時間超滞留 PR・CI/レビュー回収（`StalePrRecovery`）→ ③ バグ修正（`BugFirst`）→ ④ 通常タスク（`Normal`）」の厳格な優先順でタスクを選択しなければならない。同じ選択の層の中では、キューの順で決める。`MergeQueueRecovery` と `GlobalPriorityQueue` の同じ段階は最も早く投入したタスク（FIFO）、`LocalDeque` は先頭の項目から選ぶ。

#### REQ-WS-012：マージキュー投入時点での担当ワーカー解放
- **EARS 区分**：Event-driven
- **性質区分**：結果整合
- **検証手段**：Quint, MBT
- **根拠要件**：Q5
- **受け入れシナリオ**：`SC-005`
- **要求文**：ワーカーが担当する PR が GitHub Merge Queue へ投入されたことを観測したとき、システムは当該タスクを `InMergeQueue` へ遷移させ、担当ワーカーのリースを解放して `Idle` 状態へ戻し、次の実行可能タスクへ着手可能にしなければならない。

#### REQ-WS-013：マージキュー脱落・エラー PR の最優先スティーリング
- **EARS 区分**：Event-driven
- **性質区分**：結果整合
- **検証手段**：Quint, MBT
- **根拠要件**：Q5
- **受け入れシナリオ**：`SC-006`
- **要求文**：`InMergeQueue` 状態の PR がマージキューから脱落またはエラー終了したことを観測したとき、システムは当該 PR を最高優先度 `MergeQueueRecovery` として `GlobalPriorityQueue` へ再投入し、同一 `RepoPool` 内の空きワーカーへ最優先でスティーリング割当しなければならない。

#### REQ-WS-014：停止ワーカー残タスクの責務移譲と二重割当ゼロ
- **EARS 区分**：Event-driven
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q5
- **受け入れシナリオ**：`SC-011`
- **要求文**：担当ワーカーがハートビート失効、クォータ上限、または異常停止により `Faulted` となったとき、システムは当該ワーカーの進行中タスクおよび `LocalDeque` 残タスクを同一 `RepoPool` 内の空きワーカーへスティーリング移譲し、いかなる時点でも 1 つのタスクが複数のアクティブワーカーへ同時割当されないことを保証しなければならない。

### 4.6 複合ハートビートと即時異常検知（Q6）

#### REQ-WS-015：複合ハートビートによるリース延長判定
- **EARS 区分**：State-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q6
- **受け入れシナリオ**：`SC-008`, `SC-009`
- **要求文**：割当済みワーカーの Orca 状態が `Working` であり、かつ作業ツリー内プロセスの実行が観測されている間、システムはワーカーからの自己ハートビート送信を要求せず、活動観測ティックごとに `Lease.effective_activity_at` を現在時刻へ前進更新して当該ワーカーのリースを自動的に延長しなければならない。
- **改訂の理由**：2026-12-15 の heavy-queue の引退に合わせ、延長の信号から heavy-queue の実行を外して、作業ツリー内プロセスの観測だけにした（オーナー決定による Q6 の改訂）。作業ツリー内プロセスが観測されなければ、`Working` でも延長しない（`SC-009`）。

#### REQ-WS-016：クォータ上限およびプロセス異常終了の即時停止判定（fast-fail）
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q6
- **受け入れシナリオ**：`SC-007`
- **要求文**：もし割当済みワーカーにおいてクォータ上限（HTTP 429 または Orca 状態 `QuotaPaused`）または実行プロセスの異常終了（`Errored`）を検知した場合、システムは無活動タイムアウトの経過を待たず即座に当該ワーカーを `Faulted` と判定し、スティーリング候補へ移行しなければならない。

#### REQ-WS-017：無活動閾値および猶予期間超過によるリース失効
- **EARS 区分**：State-driven
- **性質区分**：結果整合
- **検証手段**：Quint, MBT
- **根拠要件**：Q6
- **受け入れシナリオ**：`SC-010`, `SC-011`
- **要求文**：作業ツリー内プロセスが存在せず、最終活動時刻（`effective_activity_at`）からの経過時間が当該リポジトリの `heartbeat.inactivity_timeout_sec`（既定 900 秒）と `heartbeat.grace_period_sec`（既定 120 秒）の合計を超過したとき、または `Busy` 中に `OrcaWorkerStatus::Idle` もしくは `Completed` かつ作業ツリー内プロセスなしを観測し猶予期間（`grace_period_sec`）経過または即時リコンシリエーション確認後も未完了であるとき、システムは当該リースを失効させ、担当ワーカーを `Faulted` としてタスクをスティーリング可能にしなければならない。
- **改訂の理由**：2026-12-15 の heavy-queue の引退に合わせ、失効の前提を「作業ツリー内プロセスおよび heavy-queue 実行なし」「外部プロセスなし」から「作業ツリー内プロセスなし」に改めた（オーナー決定による Q6 の改訂）。

### 4.7 スプリットブレイン防止（Q7）

#### REQ-WS-018：単調増加フェンシングトークン（`epoch`）の発行と永続化
- **EARS 区分**：Event-driven
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q7
- **受け入れシナリオ**：`SC-012`
- **要求文**：タスクの新規割当またはスティーリングが確定したとき、システムは直前の値より厳密に大きい単調増加世代番号 `FencingEpoch` を発行し、永続ストアへ原子的に保存したうえで新ワーカーへ付与しなければならない。

#### REQ-WS-019：旧 `epoch` による報告・状態更新・push 入口の拒否
- **EARS 区分**：Unwanted behavior
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q7
- **受け入れシナリオ**：`SC-012`, `SC-013`
- **要求文**：もしタスクの最新 `FencingEpoch` と一致しない旧 `epoch` を伴う完了報告、状態更新要求、または push 入口要求を受信した場合、システムは当該要求を無条件に拒否し、状態および外部成果物を一切変更してはならない。

#### REQ-WS-020：スティーリング確定時の旧ワーカー中断通知
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q7
- **受け入れシナリオ**：`SC-014`, `SC-045`
- **要求文**：タスクのスティーリングが確定し新 `FencingEpoch` が発行されたとき、システムは旧ワーカーに対して中断通知または停止指示（`InterruptWorker`）を発行しなければならない。担当 Orca Bot への引き継ぎ通知は、同一リポジトリ・タスク・新世代の起動成功を永続化してから配送し、未起動のまま配送を断念または取り消した場合は再起動後も送信してはならない。
- **停止失敗の通知先**：システムは停止命令を確定するとき、その時点の担当通知先を命令に固定しなければならない。停止失敗の通知とその再試行は、削除・同名再登録・再起動後もその宛先に限る。保存した宛先が欠けるときは明示指定された運用先へ送り、その指定もなければ未解決として永続化しなければならない。

### 4.8 スティーリング時の作業ツリー引き継ぎ（Q8）

#### REQ-WS-021：PR 既存時の新規 child worktree チェックアウト
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q8
- **受け入れシナリオ**：`SC-006`, `SC-015`
- **要求文**：対象タスクに対応するリモート PR が既に存在する状態でスティーリングを行うとき、システムは旧ワーカーの worktree に一切触れず、引き継ぎ先ワーカーへ新規 child worktree を作成してリモート PR ブランチをチェックアウトさせなければならない。

#### REQ-WS-022：PR 未作成かつ push 済みリモートブランチ存在時の新規 worktree 続行
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q8
- **受け入れシナリオ**：`SC-016`
- **要求文**：PR 未作成のまま担当ワーカーが停止し、かつリモート作業ブランチへ最新の変更が push 済みで未 push ローカル差分が存在しないとき、システムは引き継ぎ先ワーカーへ新規 child worktree を作成し、リモート作業ブランチから続行させなければならない。

#### REQ-WS-023：未 push ローカル差分残存時の差分保全（黙殺・消失禁止）
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：Quint, MBT（`Escalated` への遷移・理由・通知 1 件・差分保全。通知本文の作業ツリーのパス、生成時の宛先・経路への固定、配送の保留と試行の非消費は Quint・MBT の対象外で、Shell の結合試験 `sc_018_*` とアダプタ・保存形式の試験で検証する）
- **根拠要件**：Q8
- **受け入れシナリオ**：`SC-017`, `SC-018`
- **要求文**：もし PR 未作成の停止タスクに未 push のローカル差分（未コミット変更、未 push コミット、untracked ファイル、detached HEAD 上の変更、`git stash`、またはリモートとの diverged／upstream 未設定のいずれか）が残存している場合、システムは設定された `worktree.unpushed_diff_policy` に従い、安全引き継ぎの必要十分条件（旧ワーカーおよび作業ツリー内プロセスの終了確認済み、`.git/index.lock` 不在、rebase/merge/cherry-pick/bisect 非進行中、かつ detached HEAD でないこと）をすべて満たす場合のみ既存 worktree を引き継ぎ、1 つでも未充足・検査不能または `escalate_only` 設定であれば未保存差分ありのサマリを添えて `Escalated` へ遷移させ、差分を黙殺または消失させてはならない。このときの担当の Orca Bot への通知は、原因サマリと元の worktree の絶対パスを、通知の生成時に確定した宛先（`escalation.target_bot`）と経路の `orca-mail` 本文にだけ含めなければならず、パスが不明なら推測で埋めずに不明と明示しなければならない。もし再送を含む配送の時点で、そのリポジトリの宛先または経路が生成時と異なる、リポジトリが設定から削除されている、保存した宛先が送信できない名前である、または送信が宛先不明を否定できない失敗（拒否、形の壊れた応答）に終わった場合、システムはその通知を別の宛先・経路へ振り替えず、宛先の名前を補正せず、打ち切らず、送達済みとも扱わずに、間隔を空けて保留し、試行回数を消費してはならない。一時的な失敗は従来の間隔と試行回数で再試行してよいが、試行回数の上限に達しても通知を打ち切らずに保留しなければならない。設定は送信できない宛先の名前を受け付けてはならない。パスは標準出力・標準エラー・ログ・メトリクス・診断出力・件名・コマンド引数・配送断念の通知に出力してはならない。なお PR 未作成かつ未 push 差分が一切ないクリーン状態（`NoPrClean`）では、既定ベースブランチから新規 child worktree を作成して開始しなければならない。

### 4.9 ポイズンピル対策と権限境界（Q9）

#### REQ-WS-024：連続失敗・スティール上限、バックオフ、および `Escalated` 遷移
- **EARS 区分**：Unwanted behavior
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q9
- **受け入れシナリオ**：`SC-019`
- **要求文**：もし同一タスクまたは PR の連続失敗・スティール回数（`AttemptCount`）が増加した場合、システムは設定されたバックオフ間隔（既定 `[30, 120, 300]` 秒）に従って `Cooldown` を適用し、回数が `retry.max_attempts`（既定 3 回、設定変更可）以上に到達したときは即座に `Escalated` へ遷移させ、原因サマリ付きで担当 Orca Bot へ通知しなければならない。

#### REQ-WS-025：自動実行許可範囲と禁止操作 5 領域の無条件 `Escalated`
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q9
- **受け入れシナリオ**：`SC-020`, `SC-021`
- **要求文**：システムは自動実行を「ワーカー起動・続行／リカバリ指示・通常ブランチ作業・通常 PR 更新・通常キュー再投入」に限定し、もし `ForcePush`（履歴破壊を伴うブランチ削除を含む）、`BranchProtectionChange`、`DesignApproval`、`CiWorkflowChangeApproval`、または `ExternalRepoOperation` のいずれかを要求された場合、自動実行を拒否して無条件に `Escalated` へ遷移させなければならない。

### 4.10 担当 Orca Bot（LLM）との責務分離（Q10）

#### REQ-WS-026：決定論的フロー制御と判断・例外対応の分離
- **EARS 区分**：Ubiquitous
- **性質区分**：安全性
- **検証手段**：MBT, AST リンタ
- **根拠要件**：Q10
- **受け入れシナリオ**：`SC-019`, `SC-021`, `SC-043`
- **要求文**：システムは台帳維持、複合ハートビート、自動割当、マージキュー投入解放、脱落スティーリング、および枠・WIP・`bug-first`・依存関係の強制を決定論的ロジックのみで完結させ、要件分解、設計承認、`Escalated` 事案の原因判断、および PR マージ後の Issue 閉じ漏れ対応はすべて担当 Orca Bot へ原因サマリ（タスク ID、履歴、`epoch`、差分状態、失敗理由、または未クローズ Issue 一覧）付きで委譲しなければならない。

### 4.11 YAML 設定スキーマ検証と再読込（Q12）

#### REQ-WS-031：`worksteal.yaml` の宣言的設定と起動時 Fail-First 検証
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：PBT, MBT
- **根拠要件**：Q12
- **受け入れシナリオ**：`SC-022`, `SC-023`, `SC-024`
- **要求文**：もし起動時に読み込んだ `worksteal.yaml` に構文エラー、未知キー、必須項目欠落、型不一致、範囲外数値、重複リポジトリ、または `forbidden_models` パターンと交差する禁止モデルが含まれていた場合、システムはデーモンを起動せず、違反フィールドパスと理由を明示したエラーを出力して非ゼロ終了コードで即座に終了（Fail-First）しなければならない。

#### REQ-WS-032：設定再読込の原子的検証と失敗時の現行設定維持
- **EARS 区分**：Unwanted behavior
- **性質区分**：安全性
- **検証手段**：MBT, PBT
- **根拠要件**：Q12
- **受け入れシナリオ**：`SC-025`, `SC-036`
- **要求文**：もし稼働中の設定再読込（`worksteal reload` または `SIGHUP`）において新しい `worksteal.yaml` がスキーマ検証、変更不可フィールド制約、または現行 `Busy` ワーカー数を下回る `max_workers` 縮小禁止などの不変条件検査に失敗した場合、システムは新設定を一切適用せず現行の有効設定を原子的に維持し、検証失敗アラートを記録およびメトリクス計上しなければならない。

### 4.12 1 タスク対複数 Issue・1 タスク対 1 PR の集約規則（オーナー追記仕様 / Issue #9）

#### REQ-WS-034：ULID サロゲートキー（`TaskKey { hi: u64, lo: u64 }`）による 1 タスク対複数 Issue・1 タスク対 0..1 PR 表現と排他性
- **EARS 区分**：Ubiquitous
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q3, オーナー追記仕様（Issue #9）
- **受け入れシナリオ**：`SC-037`, `SC-040`, `SC-041`
- **要求文**：システムは全タスクのサロゲートキーに ULID（Imperative Shell・SQLite・CLI・ログの外部表現は 26 文字 Crockford Base32・128 bit 範囲厳格検証＋PBT、Functional Core 内部表現は 128 bit 純粋整数構造体 `TaskKey { hi: u64, lo: u64 }`）を用いて一意管理し、既存 `TaskKey` との重複登録を `DuplicateTaskKey` で拒否し、各タスクに重複なし昇順正規化済みの `linked_issues`（0 件以上。親なし複数 Issue まとめ・親付き sub-issue まとめ・通常 GitHub 自動同期の単独 Issue［1 要素 `linked_issues = [n]`］・既存 PR 起点リカバリ・Issue 紐付けなしローカルタスクの全パターンをダミー親 Issue なしで統一表現）、任意の `parent_issue`、および最大 1 件の `pr_number`（1 タスク＝0..1 PR）を保持しなければならず、異なるアクティブ（未完了）タスク間での同一 `IssueNumber` の重複帰属および同一 `PrNumber` の重複紐付けを拒否しなければならない。

#### REQ-WS-035：複数 Issue タスクの `blocked by` 全件解決およびタスク内自己依存の内部解決
- **EARS 区分**：State-driven
- **性質区分**：不変条件
- **検証手段**：Lean 4, Quint, MBT
- **根拠要件**：Q3, オーナー追記仕様（Issue #9）
- **受け入れシナリオ**：`SC-038`
- **要求文**：複数 Issue が紐づくタスクの `linked_issues` 内に未解決の外部 `blocked by` 依存（GitHub 上で未 `CLOSED` かつ同一タスクの `linked_issues` 外にある Issue）が 1 件以上残存している間、システムは当該タスクを `Blocked` 状態に保って着手不可とし、同一タスクの `linked_issues` 内に包含される依存 Issue は自己依存・内部解決として `blocked_by_issues` に残さず、すべての外部依存が `CLOSED` になったときにのみ `Queued` へ遷移可能としなければならない。

#### REQ-WS-036：複数 Issue タスクの最高優先度継承
- **EARS 区分**：Event-driven
- **性質区分**：安全性
- **検証手段**：Quint, MBT
- **根拠要件**：Q3, Q5, オーナー追記仕様（Issue #9）
- **受け入れシナリオ**：`SC-039`
- **要求文**：複数 Issue が紐づくタスクを同期または投入したとき、システムは `linked_issues` 内の全 Issue のラベル・属性から最も高いベース優先度（例：1 件でも `bug_first_labels` 対象 Issue が含まれれば `BugFirst`）をタスクのベース優先度として継承し、ローカル優先度上書き（`override_priority`）が存在する場合は上書きを優先し、`MergeQueueRecovery` または `StalePrRecovery` が存在する場合は上位 Tier を優先しなければならない。

#### REQ-WS-037：PR マージ後の `linked_issues` 全件 `CLOSED` 照合と閉じ漏れ通知
- **EARS 区分**：Event-driven
- **性質区分**：結果整合
- **検証手段**：Quint, MBT
- **根拠要件**：Q4, Q10, オーナー追記仕様（Issue #9）
- **受け入れシナリオ**：`SC-042`, `SC-043`
- **要求文**：タスクに対応する PR がマージされたことを観測したとき、システムはリコンシリエーションで `linked_issues` 全件が GitHub 上で `CLOSED` になったことを照合し、全件 `CLOSED`（または `linked_issues` が空）であればタスクを `Completed` へ遷移させ、猶予時間（`issue_close_verify_grace_sec`）経過後も 1 件以上が未クローズのまま残る場合は `AwaitingIssueClose` を維持しつつ閉じ漏れとして担当 Orca Bot へ未クローズ Issue 一覧付きの警告・通知（`NotifyLieutenant`）を発行し、閉じ漏れを黙殺してはならない。

---

## 5. 外部インターフェース要求

| インターフェース | 方向 | プロトコル／手段 | 境界制約・セキュリティ要件 |
| --- | --- | --- | --- |
| GitHub GraphQL API | 出力→入力 | HTTPS（`gh api graphql` または認証付きクライアント） | 定期リコンシリエーション一括取得。トークンは環境変数または資格情報管理から取得し、YAML やログへ出力しない。 |
| ローカル Webhook 受信口 | 入力 | HTTP over `127.0.0.1`（既定ループバック限定） | MVP は既存 Orca GitHub イベント連携からのローカル転送を受信。共有シークレット署名検証、最大ボディサイズ制限、非ループバック公開の既定禁止。 |
| Orca CLI | 出力→入力 | ローカルプロセス実行（`orca`） | ワーカー状態照会、起動・再開・中断通知。タイムアウトおよび終了コード検証を必須とする。 |
| Git / Worktree | 出力→入力 | ローカルプロセス実行（`git`） | リモート PR ブランチ取得、child worktree 作成、未 push / 未コミット差分検査。元 worktree 破壊や force push を禁止。 |
| ホスト資源監視 | 入力 | macOS `sysctl kern.num_files`、`lsof`（作業ツリー内プロセス） | 読み取り専用。取得失敗時は安全側（新規割当抑止）へ倒す。 |
| 担当 Orca Bot 通知 | 出力 | Orca メール／Orca Bot 通知経路 | `Escalated` 遷移時および PR マージ後の Issue 閉じ漏れ検知時に原因サマリまたは未クローズ Issue 一覧を送信。秘密情報を含めない。 |
| Prometheus メトリクス | 出力 | HTTP `GET /metrics`（既定 `127.0.0.1`、任意の有効 IP 指定可） | 読み取り専用。`vega-nas` 等からの直接収集に対応。資格情報や作業差分本文を露出しない。 |
| 永続ストア | 入出力 | ローカル SQLite（WAL モード） | 単一ライター原則、`epoch` 単調永続化、正規化 26 文字 ULID 主キー、アクティブ Issue / PR 一意制約、クラッシュ復元。 |

---

## 6. 非機能要求・検証要求（Q11, Q12）

#### REQ-WS-027：Functional Core の純粋 Rust 制約と Lean 4 定理証明
- **EARS 区分**：Ubiquitous
- **性質区分**：非機能
- **検証手段**：Lean 4, AST リンタ
- **根拠要件**：Q11
- **受け入れシナリオ**：`SC-033`
- **要求文**：システムの中核ドメインクレート `worksteal-domain` は I/O、ロック、内部可変性、`unsafe`、および浮動小数点を完全に排除し、Charon / Aeneas による Lean 4 抽出と定理証明において、7 定理（二重割当 0、枠上限厳守、旧 `epoch` 拒否、未解決依存不着手、上限超過時 `Escalated`、Issue 排他性、PR 一意性）を `sorry 0`・標準 3 公理（`propext`, `Classical.choice`, `Quot.sound`）のみ・生成物ドリフト 0・`lake build` 警告 0 で証明しなければならない。

#### REQ-WS-028：clean-room Quint 仕様と空虚仕様防止 4 条件
- **EARS 区分**：Ubiquitous
- **性質区分**：非機能
- **検証手段**：Quint, Lean 4
- **根拠要件**：Q11
- **受け入れシナリオ**：`SC-033`
- **要求文**：システムの並行状態遷移仕様は実装を参照しない clean-room 方式で Quint（`.qnt`）に記述し、Apalache・TLC・Veil→Lean による安全性および結果整合（実行可能タスクの消失 0）の検査に加え、空虚仕様防止 4 条件（ミュータント仕様での不変条件違反検出、全 action の到達可能性確認、実装関数との対応表維持、探索範囲と限界の明記）をすべて満たさなければならない。

#### REQ-WS-029：Imperative Shell の MBT・PBT・`syn` AST リンタ検証
- **EARS 区分**：Ubiquitous
- **性質区分**：非機能
- **検証手段**：MBT, PBT, AST リンタ
- **根拠要件**：Q11
- **受け入れシナリオ**：`SC-032`, `SC-033`
- **要求文**：システムの Imperative Shell（`worksteal-runtime`、`worksteal-cli`）は、Quint シミュレータ出力の ITF トレースを用いた 1:1 MBT リプレイ、壊れた YAML・生 Webhook ペイロード・GitHub GraphQL JSON に対する PBT、および `syn` クレートによる独自 AST リンタ（`worksteal-lint`）のすべてのゲートを通過しなければならない。

#### REQ-WS-030：Prometheus メトリクスおよび構造化ログ出力
- **EARS 区分**：Optional feature
- **性質区分**：非機能
- **検証手段**：MBT, AST リンタ
- **根拠要件**：Q11
- **受け入れシナリオ**：`SC-034`
- **要求文**：`metrics.enabled` が `true` の場合、システムは設定された `metrics.bind_addr`（既定 `127.0.0.1`、LAN・VPN 内明示アドレスや `0.0.0.0` を含む任意の有効 IP アドレス指定可）上で Prometheus 形式の `/metrics` エンドポイントを公開し、プール別稼働ワーカー数、キュー長、スティーリング回数、旧 `epoch` 拒否回数、`Escalated` 件数、設定再読込失敗回数、およびホスト資源使用率を出力しつつ、秘密情報およびトークン値をメトリクス・ログの双方へ一切出力してはならない。

#### REQ-WS-033：永続ストアによるクラッシュ耐性と再起動復元
- **EARS 区分**：Ubiquitous
- **性質区分**：安全性
- **検証手段**：MBT
- **根拠要件**：Q1, Q7, Q11
- **受け入れシナリオ**：`SC-035`, `SC-044`
- **要求文**：システムは SQLite WAL モードの単一ライター構成を用いてタスク状態（正規化 26 文字 ULID 主キー）、`task_issues` 紐付け、リース、ローカル上書き、および単調増加 `FencingEpoch` を原子的に永続化し、デーモンの異常終了および `launchd` による再起動後も直前の `FencingEpoch` を巻き戻さず、整合した状態からリコンシリエーションを再開しなければならない。
- **未起動の最終認可**：準備を終えて起動送信を開始するとき、システムは、その順序点より前に受理した変更をすべて反映し、現設定での対象・agent・モデル・権限、pause、資源上限、担当とリース世代、有効なゲート許可を照合しなければならない。不許可なら送信も起動試行の消費も0回とする。ローカル SQLite 上で未送信が確定している初回起動は一覧照合に依存せず送信可能性を送信前に永続化してから起動送信を開始し、以降の停止・応答喪失・終端失敗では照合または記録だけを継続する。再起動後も dispatch の取得元に応じた既定の保留範囲を維持する。
- **Run の明示切替と旧 Run 停止の優先**：DB に Run の記録が無い最初の起動だけ今の Run を記録し、記録済みの Run と異なる場合は未完了の配送の有無にかかわらず起動を拒否しなければならない（終了コード `3`）。記録と異なる Run での起動拒否では、その間は旧 Run の停止の照合も中断すること、未処理の停止の件数を「記録した Run での照合を待つ停止」と「旧 Run で担当を特定済みで新規起動を止めている停止」に分けて作業ツリーのパスを含めずに示さなければならない。受け入れ（`acknowledge-orca-run`）では、旧 Run の未完了起動および dispatch 不明の未処理停止を元の Run の一覧で照合し、1 件でも特定できなければ全件をロールバックして旧 Run の紐付けと停止義務を保持する。受け入れで旧担当を特定しただけの停止は、終了を確認するまで元の Run と対象 dispatch を保持し、その間はどのリポジトリの新規起動も配送してはならない。`doctor` は起動時と同じ判定を示し、時間の経過で Run を切り替えてはならない。
- **一覧の完全性・不在未確定・明示確認と `stop_unknown`**：送信開始後または旧 Run 照合で Orca の一覧に配送の冪等印が見つからないこと（および `request-show` の `absent`）をワーカーの未起動確定とみなしてはならない。印が見つからない照合や未読頁を含む一覧・Run 不一致は「不在未確定（`Unconfirmed`）」として保留し、自動再起動を行わず、一時的な取得失敗を除いて保留ごと・原因ごとに一度だけ担当の Orca Bot へ対象識別子と再確認手順を通知しなければならない。未起動確認済みへの遷移は、外部確認を終えた運用者が対象キーを 1 件ずつ明示指定する確認コマンド（`confirm-not-started`、全件一括ワイルドカード非提供、`--dry-run` 副作用 0、構造化ログ・SQLite 監査ログ記録、冪等）を実行した場合のみ許可する。また、`worker-stop` が終了を証明できない `stop_unknown` を返した場合は、`worker-stop` を自動再送せず、`worker-abandon` への自動代替も行わず、`worker-show` による状態確認監視と担当の Orca Bot への 1 回通知へ切り替え、`worker-show` で終了が確認できた場合のみ停止完了へ収束させなければならない。
- **Run 変更時の回復**：旧 Run の未完了の配送について、旧ワーカーの有無・停止を照合できない間は回復を保留し、新しいワーカーを起動してはならない。照合後（または運用者の明示確認後）、運用者がタスクを再割当可能にしたとき、システムは作業ツリーを保全し、新しい世代の起動を 1 回だけ行い、結果を永続化しなければならない。回復に使う作業ツリーは保存済みパスでも旧担当の枝・現在のチェックアウト・Git の登録位置の一致を必要とする。旧担当の終了確認とゲート記録の間に Run が再変更された場合、ゲート記録だけを継続しなければならない。
- **停止時の配送**：起動前照合中に停止を受けた場合、システムは新規起動を中止しなければならない。起動開始後に停止を受けた場合、システムは得られた dispatch とゲート記録の結果を永続化し、成否が不明なら次回照合に必要な配送を残さなければならない。起動前の照合中断で試行数を消費してはならない。停止時の照合で既存の担当を特定できた場合、システムは dispatch、作業ツリー、必要なゲート記録を保持し、未使用の試行予約を一度だけ戻さなければならない。起動応答を失った後の一覧に印が見えない場合、システムは試行上限の前後を問わず同じ配送キーで照合を続け、再起動後は新規起動より先に印を照合して起動済みの担当を記録しなければならない。同時に期限を迎えた配送も含め、応答を失った起動は照合と必要なゲート記録が完了するまで全プールの新規起動を保留し、保留した配送の試行を消費してはならない。正常な起動応答に含まれた dispatch が永続化済みで、ゲート記録だけを待つ間は、同じタスクの新規起動とゲート対象の後続起動を保留し、他の非ゲート配送は通常どおり進める。再起動時に dispatch の取得元を確認できない場合は全体の保留を続ける。

---

## 7. 設計および運用上の制約

1. **モデル利用制約**：特定モデル名のハードコードは行わず、各リポジトリの `worksteal.yaml` に宣言された `forbidden_models`（任意・既定 `[]`、大文字小文字無視グロブ照合）と `allowed_models` が交差する場合に起動時・再読込時の境界で拒否する汎用規則を強制する。
2. **秘密情報非露出**：GitHub トークン、Webhook シークレット、SSH 鍵、個人資格情報は `worksteal.yaml` に平文記載せず、環境変数名参照または OS 資格情報管理に限定する。
3. **仕様汚染防止**：段 1 で作成する Quint 仕様（`.qnt`）は本文書および Gherkin シナリオのみから記述し、Rust 実装から逆算してはならない。
4. **ツールチェイン分離**：Veil（仕様側 Lean）と Aeneas（実装側 Lean）は要求する Lean バージョンが異なる可能性があるため、ディレクトリ・`lean-toolchain`・CI ジョブを完全に分離する。
5. **単一ライター制約**：永続ストアおよびスケジューラ状態機械への書き込みはデーモン内の単一イベントループに集約し、複数プロセスからの同時書き込みを禁止する。

---

## 8. 検証計画と形式検証の限界・TCB

### 8.1 検証層の役割分担

| 検証層 | 対象範囲 | 主な検証対象性質 | 適用ツール・手段 |
| --- | --- | --- | --- |
| 仕様検証（形式モデル） | 並行イベント、リース失効、Webhook 遅延・重複・順序逆転、複数集約横断遷移 | 安全性、結果整合（実行可能タスクの消失 0） | Quint (`quint run`/`test`), Apalache, TLC, Veil → Lean 4 |
| 実装検証（Functional Core） | `worksteal-domain` の純粋状態遷移・判定器・Domain Primitive | 不変条件、7 定理（二重割当 0、枠上限厳守、旧 `epoch` 拒否、未解決依存不着手、上限超過時 `Escalated`、Issue 排他性、PR 一意性） | Charon, Aeneas → Lean 4（`sorry 0`、標準 3 公理） |
| 実装検証（Imperative Shell） | `worksteal-runtime`、`worksteal-cli`、永続ストア、外部境界アダプタ | 仕様との 1:1 一致、クラッシュ復元、不正入力耐性、構造規約 | Quint ITF MBT リプレイ、PBT（`proptest` 等）、`worksteal-lint`（`syn` AST リンタ） |

### 8.2 空虚仕様防止 4 条件および結果整合の公正性前提

Quint 仕様が「前提条件が厳しすぎて遷移できないため違反 0 になる」空虚な仕様へ陥ることを防ぐため、以下 4 条件を必須ゲートとする。

1. **ミュータント違反確認**：意図的に不変条件を破るミュータント仕様を作成し、モデル検査が確実に `[violation]` を返すことを確認する。
2. **全 action 到達確認**：定義したすべての action が到達可能であり、Gherkin の具体シナリオを `quint test` で再生できることを確認する。
3. **実装対応表の維持**：Quint の状態変数・action と `worksteal-domain` の型・関数の対応表を設計文書および PR で維持する。
4. **探索範囲と限界の明記**：Apalache のステップ上限や TLC の有限定数（タスク数・ワーカー数・リポジトリ数）と、その外側に残る限界を明記する。

また、`REQ-WS-028` の結果整合（「実行可能タスクの消失 0」）は TLC 上で以下の時相述語および弱公正性前提（Weak Fairness）の下で検査する。

- **形式述語**：すべての実行可能タスク `t` について、`[] (Executable(t) => <> (Assigned(t) \/ Completed(t) \/ Escalated(t) \/ Excluded(t)))` が成り立つこと（ここで `Executable(t)` は `t` が `Queued` であり、`blocked_by_issues` が空、かつ除外フラグがともに `false` であることを指す）。
- **TLC 公正性前提**：(1) スケジューラ評価（`schedule_and_steal`）、定期 GraphQL リコンシリエーション、および時刻進行（`tick`）に対して弱公正性を仮定する、(2) デーモンおよび対象リポジトリが一時停止状態（`paused`）に永続滞留しないこと、およびグローバルホスト資源が上限超過状態に永続滞留せず有限時間で回復することを仮定する。

### 8.3 形式検証の限界と信頼計算基盤（TCB）

形式検証はすべての不具合を排除する万能手段ではない。本システムにおける信頼計算基盤（TCB）および限界を以下に明示する。

- **TCB の範囲**：Lean 4 カーネルおよび標準 3 公理（`propext`, `Classical.choice`, `Quot.sound`）、Charon / Aeneas の変換器、Rust コンパイラ（`rustc`）、Quint / Apalache / TLC / Z3、SQLite エンジン、macOS カーネル、および実行ハードウェア。
- **証明境界外の領域**：ネットワーク I/O、GitHub API 側の仕様変更、Orca CLI の実プロセス挙動、ファイルシステム障害、および「SRS の要求自体が運用者の真の意図と一致しているか」は定理証明の対象外である。また、push 入口の旧 `epoch` 拒否は worktree 固有の `pre-push` フック（`worksteal verify-epoch` 呼び出し）で強制するが、ワーカーが `git push --no-verify` 等でローカルフックを意図的に迂回した場合の遮断はローカルプロセス境界の限界であり、GitHub 側のブランチ保護規則・必須 CI チェック・Merge Queue による多層防御で補完する。その他の境界外領域は Gherkin 受け入れシナリオ、ITF 1:1 MBT、境界 PBT、および `--dry-run` / `pause` の運用安全網で補完する。

---

## 9. Q1〜Q12＋オーナー追記仕様 完全トレーサビリティ表

| 確定要件 | 要件要約 | SRS 要求 ID | Gherkin シナリオ ID | 検証層 | 設計・スキーマ参照先 |
| --- | --- | --- | --- | --- | --- |
| Q1 | `launchd` 常駐＋CLI、`--dry-run`、観測モード、即時 `pause`/`resume`、非破壊操作 | `REQ-WS-001`, `REQ-WS-002`, `REQ-WS-003`, `REQ-WS-004`, `REQ-WS-033`, `REQ-WS-038` | `SC-001`, `SC-020`, `SC-021`, `SC-026`, `SC-027`, `SC-035`, `SC-047`, `SC-048` | Lean 4, Quint, MBT, PBT, AST リンタ | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q2 | 複数リポジトリプール分離＋グローバルホスト資源上限 | `REQ-WS-005`, `REQ-WS-006`, `REQ-WS-007` | `SC-002`, `SC-028`, `SC-029`, `SC-036` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q3 | GitHub 一次真実同期（DAG `blocked by`）＋ローカル明示操作ハイブリッド | `REQ-WS-008`, `REQ-WS-009`, `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036` | `SC-001`, `SC-003`, `SC-030`, `SC-037`, `SC-038`, `SC-039`, `SC-040`, `SC-041` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q4 | ローカル Webhook＋定期 GraphQL ポーリングの同一冪等遷移関数集約＋マージ後照合 | `REQ-WS-010`, `REQ-WS-037` | `SC-031`, `SC-032`, `SC-042`, `SC-043` | Quint, MBT, PBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q5 | ForkJoinPool 2 層キュー、マージキュー投入解放、脱落・停止スティーリング、優先度継承 | `REQ-WS-011`, `REQ-WS-012`, `REQ-WS-013`, `REQ-WS-014`, `REQ-WS-036` | `SC-001`, `SC-004`, `SC-005`, `SC-006`, `SC-011`, `SC-039` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q6 | 複合ハートビート、429/異常終了 fast-fail、15 分＋猶予 2 分リース失効 | `REQ-WS-015`, `REQ-WS-016`, `REQ-WS-017` | `SC-007`, `SC-008`, `SC-009`, `SC-010`, `SC-011` | Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q7 | 単調増加 `epoch` 発行・旧 `epoch` 拒否・旧ワーカー中断通知の二段守り | `REQ-WS-018`, `REQ-WS-019`, `REQ-WS-020`, `REQ-WS-033` | `SC-012`, `SC-013`, `SC-014`, `SC-035` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q8 | 作業ツリー引き継ぎ 3 分岐と未 push 差分の黙殺・消失禁止 | `REQ-WS-021`, `REQ-WS-022`, `REQ-WS-023` | `SC-006`, `SC-015`, `SC-016`, `SC-017`, `SC-018` | Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q9 | ポイズンピル 3 回上限＋バックオフ、許可範囲限定と禁止操作 5 領域 `Escalated` | `REQ-WS-004`, `REQ-WS-024`, `REQ-WS-025` | `SC-019`, `SC-020`, `SC-021` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q10 | 定常の決定論的フロー制御と担当 Orca Bot（LLM）の判断・例外・閉じ漏れ対応の責務分離 | `REQ-WS-026`, `REQ-WS-037` | `SC-019`, `SC-021`, `SC-042`, `SC-043` | Quint, MBT, AST リンタ | [domain-and-crates.md](../design/domain-and-crates.md) |
| Q11 | 形式検証 2 層分離（Lean 4 7 定理 / Quint / MBT / PBT / AST リンタ / Prometheus） | `REQ-WS-027`, `REQ-WS-028`, `REQ-WS-029`, `REQ-WS-030`, `REQ-WS-033` | `SC-032`, `SC-033`, `SC-034`, `SC-035` | Lean 4, Quint, MBT, PBT, AST リンタ | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
| Q12 | `worksteal.yaml` 宣言的記述、起動時 Fail-First 検証、再読込原子維持、PBT | `REQ-WS-031`, `REQ-WS-032` | `SC-022`, `SC-023`, `SC-024`, `SC-025`, `SC-036` | PBT, MBT | [config-schema.md](../design/config-schema.md) |
| オーナー追記仕様（Issue #9） | ULID サロゲートキー（`TaskKey { hi, lo }`）、1 タスク対複数 Issue・0..1 PR、Issue 排他性・PR 一意性、依存全件解決、最高優先度継承、マージ後全件 `CLOSED` 照合 | `REQ-WS-034`, `REQ-WS-035`, `REQ-WS-036`, `REQ-WS-037` | `SC-037`, `SC-038`, `SC-039`, `SC-040`, `SC-041`, `SC-042`, `SC-043` | Lean 4, Quint, MBT | [domain-and-crates.md](../design/domain-and-crates.md), [config-schema.md](../design/config-schema.md) |
