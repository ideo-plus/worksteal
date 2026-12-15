# `verification/lean-aeneas`（実装側 Lean 4 / Charon・Aeneas 検証環境）

> 言語: [English](README.md) | **日本語**
>
> 本書は英語正本（[README.md](README.md)）の日本語訳である。両版に差異がある場合は、英語正本である [README.md](README.md) を優先する。

本ディレクトリは、`crates/worksteal-domain`（Functional Core）と `tools/syn-check/judge`（`syn-check` の純粋判定器）を Charon / Aeneas により Lean 4 へ自動抽出し、ゼロゲート 5 条件の下で定理証明を行う独立 Lean 4 プロジェクトである。

## 4 軸完全分離（`verification/lean-veil/` との独立性）

- **ディレクトリ**：`verification/lean-aeneas/`（`verification/lean-veil/` とは完全分離）
- **`lean-toolchain`**：`leanprover/lean4:v4.36.0`（Aeneas バックエンド準拠、`lean-veil` の `v4.35.0` と独立）
- **`lakefile.lean`**：Aeneas Lean ライブラリ（`.aeneas/backends/lean`）のみを参照し
- **CI ジョブ**：`.github/workflows/ci.yml` の `Lean 4 Aeneas Zero Gates`（キャッシュキー接頭辞 `lean-aeneas-*`）と、その結果を必ず報告する `Lean Verify Gate`。Veil 系のジョブ・キャッシュとは共有しない
- **Aeneas の版**：[aeneas-version](aeneas-version) の 1 ファイルを正本とし、CI はこの版のリリース資産（実行ファイルと Linux 向けビルド済み Lean ライブラリ）を取得する。取得した資産と `elan` 本体のリリースアーカイブ（`v4.5.0`）は、[tool-assets.sha256](tool-assets.sha256) の SHA-256 と照合してから展開・実行する

## 構成

| パス | 内容 |
| --- | --- |
| `WorkstealDomain.lean` / `SynCheckJudge.lean` | Charon / Aeneas の生成物（手で編集しない） |
| `WorkstealDomainProofs/` | `worksteal-domain` の不変条件 `WellFormed` と 7 定理の証明（責務ごとにモジュール分割。`Spec/` は部品の仕様、`Invariant/` は `WellFormed` とその核 `WFCore`、`Preservation/` は公開 29 遷移の保存と到達可能性（`Step`・`Reachable`）、`Scheduler/` は `SchedulerState` 層の整合条件と到達可能性、`Theorems/` は 7 定理） |
| `SynCheckJudgeProofs/` | 判定器の閾値境界・単調性・判定表・層境界・ロック列走査の証明 |
| `AxiomAudit.lean` | 推移的な公理監査（証明ファイルの import 網羅、抽出モデルと証明モジュールの全定数の走査、必須定理の存在と `collectAxioms` を検査） |
| `scripts/extract.sh` | 2 クレートの再抽出（`--check` でドリフト検査） |
| `scripts/verify.sh` | ゼロゲート 5 条件の一括検証（CI だけで流す） |
| `scripts/lean_lock.py` | 手元の抽出を Mac 全体で 1 本に絞るロック |

## 証明の進捗（段 2 追補 #26 完了時点）

| 定理 | 状態 | Lean 名 |
| --- | --- | --- |
| 1 `no_double_assignment` | `WellFormed` を仮定した状態の性質と、任意の到達可能状態での成立を証明 | `no_double_assignment`、`no_double_lease`、`no_double_assignment_reachable`、`no_double_lease_reachable` |
| 2 `repo_worker_cap_preserved` | (i) 稼働数の上限：`busy_count` の仕様と稼働数未満への縮小の拒否は無条件、上限は `WellFormed` を仮定した形と任意の到達可能状態で証明。(ii) 越境割当なし：`SchedulerState` 層の整合条件 `SchedulerWellFormed`（各プールの `WellFormed`、プール間のワーカーキーの素性、`RepoKey` の一意性）が到達可能な状態で保たれ（プール単位の 28 遷移が新しい `WorkerKey` を持ち込まないことは `poolStep_noNewWorkers` で証明）、あるプールの有効リースのワーカーが他のどのプールのスロットにも現れないことを証明。`add_pool` と `SchedulerState::register_worker` のプール間重複の拒否、`add_pool` の `is_well_formed` 検査による拒否、`remove_pool` の拒否 2 本は全正当性で示した。`set_host_budget`・`remove_pool` は `SchedulerWellFormed` を保つ | `repo_worker_cap_preserved`、`reload_rejects_shrink_below_busy`、`repo_worker_cap_reachable`、`no_cross_repo_assignment`、`no_cross_repo_assignment_reachable`、`schedReachable_wellFormed`、`poolStep_noNewWorkers`、`add_pool_rejects_cross_pool_worker`、`scheduler_register_worker_rejects_unknown_repo`、`scheduler_register_worker_rejects_duplicate`、`schedulerWellFormed_set_host_budget`、`schedulerWellFormed_remove_pool`、`remove_pool_rejects_not_found`、`remove_pool_rejects_busy`、`add_pool_rejects_ill_formed` |
| 3 `stale_epoch_rejected` | `verify_fencing` と 2 つの `&mut` 入口について無条件に証明（プール不変を含む） | `stale_epoch_rejected`、`stale_epoch_rejected_complete`、`stale_epoch_rejected_update` |
| 4 `blocked_task_never_assigned` | 状態の性質（`WellFormed` を仮定）、公開 29 遷移の後も成り立つこと、任意の到達可能状態での成立、割当（`schedule_next` / `steal_task` / `schedule_and_steal`）が `Assigned` にしたタスクは遷移前から未解決依存を持たないことを証明 | `blocked_task_never_assigned`、`blocked_task_never_assigned_step`、`blocked_task_never_assigned_reachable`、`schedule_next_assigns_only_unblocked`、`steal_task_assigns_only_unblocked`、`schedule_and_steal_assigns_only_unblocked` |
| 5 `poison_pill_escalated` | Merge Queue 脱落の失敗遷移 `apply_ejection_to_task` と公開入口 `on_merge_queue_ejected` を全正当性で証明。ハートビート側の失敗遷移 `fault_worker_and_release` は、`global_queue` と担当スロットの deque の長さの和が `Usize.max` 未満という容量仮定の下で全正当性、仮定なしで部分正当性で証明。公開入口 `evaluate_heartbeat`（担当タスクのリースが失効した場合）と `apply_github_observation`（既存の `InMergeQueue` のタスクへの `Ejected` 観測でタスクが `InMergeQueue` を離れた場合）は部分正当性で証明（観測経路の `NotifyLieutenant` は遷移後のタスクの PR を載せる）。いずれも新しい試行回数を載せた `NotifyLieutenant` の生成を含む。入口 2 本の前提が実装で満たされることは Rust の回帰試験（`heartbeat_fast_fail_at_retry_limit_escalates_and_notifies`・`ejected_observation_at_retry_limit_escalates_and_notifies_with_task_pr`）で確かめている | `poison_pill_escalated`、`poison_pill_escalated_on_ejected`、`poison_pill_escalated_fault`、`poison_pill_escalated_fault_ok`、`poison_pill_escalated_heartbeat`、`poison_pill_escalated_observation` |
| 6 `issue_disjointness_preserved` | 公開 29 遷移での保存（部分正当性）と任意の到達可能状態での成立と、拒否側（新規投入・GitHub 観測の新規作成・既存タスク）を証明。拒否側は全正当性で、新しい `TaskKey`（既存タスクと重複しないキー。重複すると先に走る重複検査で `Err DuplicateTaskKey` になる）を前提に、新規投入と観測の新規作成は衝突があれば必ず `Err IssueAlreadyOwned`、既存タスクへの観測は衝突があれば必ず `Err IssueAlreadyOwned`（既存タスクでは古い観測・Completed・適用不能のときの無視 `IgnoredOutcome` を含む）を返し、プールを変更しない。`normalize_issue_list`（挿入ソートと重複除去）・`has_common_issue`・`filter_internal_blockers`・`Task::new` の仕様（成功時の値と失敗しないこと）が前提 | `issue_disjointness_preserved`、`issue_disjointness_reachable`、`issue_disjointness_rejects_enqueue`、`issue_disjointness_rejects_observation_new`、`issue_disjointness_rejects_observation_existing` |
| 7 `pr_uniqueness_preserved` | `link_pr_to_task` の拒否側（全正当性、プール不変を含む）、受理側と公開 29 遷移での保存（部分正当性）と任意の到達可能状態での成立、GitHub 観測（新規作成・既存タスク）の拒否側（全正当性）を証明。観測の拒否側は、先に走る Issue 検査により結論が「`Err IssueAlreadyOwned` または `Err PrAlreadyLinked`」（既存タスクでは無視を含む）の選言になる。Issue 衝突がないと仮定した鋭い形（`*_exact`）では必ず `Err PrAlreadyLinked`（既存タスクでは無視を含む）を返す | `pr_uniqueness_rejects_link`、`pr_uniqueness_preserved`、`pr_uniqueness_reachable`、`pr_uniqueness_accepts_link`、`pr_uniqueness_rejects_observation_new`、`pr_uniqueness_rejects_observation_existing`、`pr_uniqueness_rejects_observation_new_exact`、`pr_uniqueness_rejects_observation_existing_exact` |
| `Escalated` の外部要因と手動完了（G1・Q3・G7） | `escalate_task`（禁止操作・引き継ぎ不能な未 push 差分による `Escalated`）と `complete_escalated_task`（`Escalated → Completed`）の保存（部分正当性）、拒否 4 本（全正当性、プール不変）、受理（全正当性）。`escalate_task` の受理は、`Escalated`・リースなし・`next_retry_at = none`・`attempts` 不変・有効リースがあった場合の担当スロットの `Idle`・担当なし化・`NotifyLieutenant` の生成を示す。`complete_escalated_task` の受理は、`Completed`・`attempts = 0`・`unclosed_issue_notified = false` を示す。既存の `Escalated` のタスクへの `apply_github_observation` は、観測の種別（`Open`・`InMergeQueue`・`Merged`・`Ejected`）によらず、`ok` で返ったならばそのタスクを `Escalated`・リースなしのまま保つ（部分正当性。メタデータと依存の同期は適用し、復帰前に新しい外部依存を取り込む）。直接入口 `on_merge_queue_entered`・`on_merge_queue_merged` は `Escalated` のタスクについて `Ok(ObservationIgnored)`・プール不変を返す（全正当性） | `wf_escalate_task`、`escalate_task_rejects_not_found`、`escalate_task_rejects_terminal`、`restricted_action_escalated`、`wf_complete_escalated_task`、`complete_escalated_task_rejects_not_found`、`complete_escalated_task_rejects_non_escalated`、`complete_escalated_task_accepts`、`escalated_preserved_by_observation`、`escalated_ignores_merge_queue_entered`、`escalated_ignores_merge_queue_merged` |
| `is_well_formed`（G4） | 実行時判定 `is_well_formed` が失敗せず、`true` を返したならば `WellFormed` であること。`is_well_formed` は健全性（`= ok true → WellFormed`）を Lean 4 で証明済みで、完全性（`WellFormed → = ok true`）は Rust の単一フィールド破壊テスト（`is_well_formed_matches_assert_well_formed_on_single_field_corruptions`）とランダム遷移テストで裏付けている（Lean の完全性証明は任意） | `is_well_formed_sound`、`is_well_formed_nofail` |
| `WellFormed` の充足可能性 | `RepoPool::new` の初期状態と、`Assigned` タスク・有効リース・稼働スロットを持つ非空の具体例の両方で成り立つことを証明 | `wellFormed_new`、`wellFormed_witness` |
| `WellFormed` の遷移保存（到達可能性） | 公開 29 遷移（基本 26 遷移と複合 3 遷移 `apply_github_observation`・`schedule_and_steal`・`evaluate_heartbeat`）について、Lean の評価が `ok` で返ったステップ（`Step`）が `WellFormed` を保存し、`RepoPool::new` から到達できる状態（`Reachable`。共有 `next_epoch` の前進 `bump` を含む）がすべて `WellFormed` を満たすことを証明。`Step` は `Err DuplicateTaskKey` などの内側のエラーで返ったステップも含み、Rust が操作を受理したことの証拠ではない。Rust 側では同じ条件を `assert_well_formed` で検査し、公開遷移の無作為列（300 系列 × 120 歩）で反例がないことを確かめている | `wellFormed_basicStep`、`wf_<遷移名>`（26 本）、`wf_apply_github_observation`、`wf_schedule_and_steal`、`wf_evaluate_heartbeat`、`wellFormed_step`、`wellFormed_mono_epoch`、`reachable_wellFormed` |

### 定理の形（保存は部分正当性、拒否は全正当性）

- **保存定理は部分正当性。** 29 遷移の `WellFormed` 保存（`wf_<遷移名>`、`Step`、`wellFormed_step`）は「遷移が `ok` で返ったならば」の形で書く。Aeneas の `spec`（`⦃ ⦄`）と `dspec` はどちらも失敗（`fail`）を許さない。遷移は `global_queue`・`local_deque`・タスク列へ `Vec.push` し、その長さの上界は `WellFormed` の外にあるため、全正当性には長さの仮定が要り、到達可能性（`ok` で返ったステップの列）と噛み合わない。定理 5 のハートビート側（`fault_worker_and_release`・`evaluate_heartbeat`）も、上限判定の前に deque を `global_queue` へ移すため部分正当性で示す。
- **拒否定理は全正当性。** 拒否定理（`stale_epoch_rejected*`・`pr_uniqueness_rejects_link`・`issue_disjointness_rejects_*`・`pr_uniqueness_rejects_observation_*`）は、衝突などの条件の下で「必ず `Err ...` を返し、プールを変更しない」ことを `⦃ r p' => ... ⦄` で示す。拒否はプールへの `push` より前に決まる。途中で通る `Task::new`・`normalize_issue_list`・`filter_internal_blockers` の `push` は新しく作るベクタへのもので、長さが入力スライス以下なので失敗しない（`Spec/Total.lean`）。
- **命名規約。** `*_spec` は全正当性（`⦃ ⦄`）、`*_ok` は部分正当性（`= ok x` を仮定する）、`*_nofail` は失敗しないこと（`⦃ _ => True ⦄`）を表す。`spec_of_nofail_ok` で `*_nofail` と `*_ok` から `*_spec` を合成する。`PSpec` というコンビネータは置かず、`Spec/PSpec.lean` の `bind_eq_ok` と、`= ok` の仮定を剥がすマクロ（`pstep` / `pmut` / `pidx` / `pfinish` / `pnorm`）で代える。
- **前提（29 遷移以外でプールを書き換えない）。** `RepoPool` のフィールドは Rust 上すべて `pub` で、Shell が直接書き換えれば `Step` の外でプールが変わる。`Reachable`（`Preservation/Reach.lean`）はこの前提の下での到達可能性であり、強制は段 3 の境界検査（`worksteal-lint` など）で扱う。
- **`SchedulerState` 層の前提。** `SchedulerState` にはプールへ処理を振り分ける抽出関数がないため、`SchedStep.pool`（`Scheduler/WellFormed.lean`）は、Shell が `pools[i]` と共有の `next_epoch` を借用してプール単位の遷移を呼ぶ操作を手で持ち上げたものである。前提は 1 つである。`SchedulerState` が管理するプールへのワーカー登録は `SchedulerState::register_worker` を通す。`SchedStep.pool` が持ち上げるのは、公開 29 遷移から `RepoPool::register_worker` だけを関数の同一性で除いた 28 遷移 `PoolStep`（`Preservation/Keys.lean`）である。28 遷移が新しい `WorkerKey` を持ち込まず（`NoNewWorkers`）、リポジトリキーを変えないことは `poolStep_noNewWorkers`・`poolStep_keys` で機械証明しており、`SchedStep.pool` に意味的な前提は置かない。`add_pool` は取り込むプールを `is_well_formed` で検査し、`true` を返したならば `WellFormed` であること（`is_well_formed_sound`）から取り込んだプールの `WellFormed` を導くので、`SchedStep.add_pool` も前提を置かない。永続化からの復元（hydrate）は「永続化済みの `next_epoch` で `SchedulerState::new` → プールごとに `add_pool`」とし、復元した状態は `SchedReachable` に入る。Quint 仕様ではワーカーの所属リポジトリが `workerRepo` で固定され、プール間の重複が構成上起きないため、`SchedulerState::register_worker` に対応する action は置かない。

`WellFormed` が読むのはタスクとスロットの「核」（`Invariant/Core.lean` の `taskCore` / `slotCore`）と `max_workers` だけである。キュー・deque・優先度・除外フラグ・時刻だけを変える遷移は、核が変わらないこと（`wellFormed_congr`）で閉じる。

`tools/syn-check/judge` の判定器証明（`SynCheckJudgeProofs/`）は 4 モジュールとも完了している。

## ゼロゲート 5 条件

1. **生成物ドリフト = 0**：`scripts/extract.sh --check` により、2 クレートの再抽出結果とコミット済みモデルの差分が 0。
2. **`lake build` 警告 = 0**：全ライブラリで `warningAsError := true` の下、警告 0・エラー 0 で通過。
3. **推移的な未解釈公理参照 = 0**：`AxiomAudit.lean` が、証明ディレクトリ配下の全ファイルが監査対象に import されていることを確かめたうえで、抽出モデル（モジュールごとに起点数の下限あり）の `.Insts.` 以外の全定義から依存を推移的にたどり、Aeneas が生成した `axiom` を含む標準 3 公理以外へ到達しないことを検査する。
4. **`sorry` / `admit` = 0**：手書き証明ファイルに `sorry` / `admit` と信頼を逃がす構文（`native_decide`、修飾子や同じ行の前置きに関係なく `axiom` / `opaque` 宣言、`set_option linter.* false` など）が 0 件。`scripts/check_forbidden.py` がコメントと文字列リテラルを除いて照合し、ファイルを読めない場合は 0 件と見なさず失敗する。
5. **標準 3 公理のみ**：証明モジュールで定義された全定数（`private` を含む）を、`AxiomAudit` 独自の推移的走査で検査し、依存公理が `{propext, Classical.choice, Quot.sound}` の部分集合であることを確かめる。これとは別に、必須定理（`requiredTheorems` に列挙）だけは、定理（`theorem`）として宣言されていることと、`Lean.collectAxioms`（`#print axioms` と同じ走査）でも標準 3 公理のみであることを個別に検査する。補助補題など必須定理以外の定数は独自走査だけで検査し、2 つの走査結果の突き合わせは行わない。

## 実行方法

手元で流すのは、Charon と Aeneas による抽出だけにする。`lake build` の全体と証明の検査（`verify.sh`）は CI だけで流す。Lean に関わる入力を変えた PR では、CI の `Lean 4 Aeneas Zero Gates` が `verify.sh` を流す。`verify.sh` は GitHub Actions の外では動かずに止まる。

`extract.sh` は、何かを流す前に Mac 全体で 1 つのロック（`$HOME/.cache/lean/lean.lock`、`WORKSTEAL_LEAN_LOCK_FILE` で変えられる）を取る。既定の置き場はほかのリポジトリ（fraktor-rs・fraktory）の Lean の抽出と共通なので、リポジトリをまたいでも抽出は同時に 1 本までになり、2 本目は 1 本目が終わるまで待つ。ロックは、持っているプロセスがどう終わってもカーネルが外す。中断や停止のシグナルは抽出のすべてのプロセス（Charon・cargo・Aeneas）に届き、残ったプロセスはロックを外す前に終わらせる。ロックの中から呼ばれた場合は自分を待たず、GitHub Actions ではロックを取らない。`.aeneas/charon` や `.aeneas/aeneas` を直接呼ぶとロックを通らないので、必ず `extract.sh` を通す。`.aeneas/backends/lean` の中では `lake` を実行しない（共有インストールへ依存パッケージが展開されるため）。

```sh
# 再抽出（WorkstealDomain.lean と SynCheckJudge.lean を更新）
bash verification/lean-aeneas/scripts/extract.sh

# コミット済みのモデルと抽出し直したものが一致すること（ドリフト 0）を確かめる
bash verification/lean-aeneas/scripts/extract.sh --check
```

`scripts/check_pr.sh` の `[11/11]` は、次のいずれかに当てはまる場合に、ドリフト検査の `extract.sh --check` を実行する（Aeneas・Charon と、Charon が要る Rust nightly が必要になる）。どれにも当てはまらない場合だけスキップする。

- `origin/main` とのマージベースを求められない場合（安全側で実行する）。
- マージベースからの差分（コミット済み・未コミットを問わない）が監視対象パスに及ぶ場合。
- 監視対象パスに未追跡ファイルがある場合（Git の `status.showUntrackedFiles` 設定に関係なく検出する）。

監視対象パスは `crates/worksteal-domain`、`tools/syn-check/judge`、`verification/lean-aeneas`、`Cargo.toml`、`Cargo.lock`、`tools/syn-check/Cargo.toml`、`tools/syn-check/Cargo.lock`、`.github/workflows/ci.yml` である。Git の検査そのものが失敗した場合は、変更なしと見なさずに `check_pr.sh` を失敗させる。
