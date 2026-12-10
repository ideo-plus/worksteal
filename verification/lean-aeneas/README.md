# `verification/lean-aeneas`（実装側 Lean 4 / Charon・Aeneas 検証環境）

本ディレクトリは、`crates/worksteal-domain`（Functional Core）と `tools/syn-check/judge`（`syn-check` の純粋判定器）を Charon / Aeneas により Lean 4 へ自動抽出し、ゼロゲート 5 条件の下で定理証明を行う独立 Lean 4 プロジェクトである。

## 4 軸完全分離（`verification/lean-veil/` との独立性）

- **ディレクトリ**：`verification/lean-aeneas/`（`verification/lean-veil/` とは完全分離）
- **`lean-toolchain`**：`leanprover/lean4:v4.36.0`（Aeneas バックエンド準拠、`lean-veil` の `v4.35.0` と独立）
- **`lakefile.lean`**：Aeneas Lean ライブラリ（`.aeneas/backends/lean`）のみを参照し、`heavyQueueGuard` によりローカルでのキュー外 `lake build` を防止
- **CI ジョブ**：`.github/workflows/ci.yml` の `Lean 4 Aeneas Zero Gates`（キャッシュキー接頭辞 `lean-aeneas-*`）と、その結果を必ず報告する `Lean Verify Gate`。Veil 系のジョブ・キャッシュとは共有しない
- **Aeneas の版**：[aeneas-version](aeneas-version) の 1 ファイルを正本とし、CI はこの版のリリース資産（実行ファイルと Linux 向けビルド済み Lean ライブラリ）を取得する。取得した資産と elan 本体のリリースアーカイブ（`v4.5.0`）は、[tool-assets.sha256](tool-assets.sha256) の SHA-256 と照合してから展開・実行する

## 構成

| パス | 内容 |
| --- | --- |
| `WorkstealDomain.lean` / `SynCheckJudge.lean` | Charon / Aeneas の生成物（手で編集しない） |
| `WorkstealDomainProofs/` | `worksteal-domain` の不変条件 `WellFormed` と 7 定理の証明（責務ごとにモジュール分割。進捗は下表のとおりで、遷移保存・定理 6・一部の経路は #21 / #22 で継続する） |
| `SynCheckJudgeProofs/` | 判定器の閾値境界・単調性・判定表・層境界・ロック列走査の証明 |
| `AxiomAudit.lean` | 推移的な公理監査（証明ファイルの import 網羅、抽出モデルと証明モジュールの全定数の走査、必須定理の存在と `collectAxioms` を検査） |
| `scripts/extract.sh` | 2 クレートの再抽出（`--check` でドリフト検査） |
| `scripts/verify.sh` | ゼロゲート 5 条件の一括検証 |

## 証明の進捗（段 2c 時点）

| 定理 | 状態 | Lean 名 |
| --- | --- | --- |
| 1 `no_double_assignment` | `WellFormed` を仮定した状態の性質として証明 | `no_double_assignment`、`no_double_lease` |
| 2 `repo_worker_cap_preserved` | (i) 稼働数の上限：`busy_count` の仕様と稼働数未満への縮小の拒否は無条件、上限は `WellFormed` を仮定して証明（遷移保存は #21 / #22）。(ii) 越境割当なし：未着手。単一 `RepoPool` の遷移は自プールのスロットにしか割り当てないが、`SchedulerState` はプールをまたぐ `WorkerKey` の一意性を検査していないため、#22 で `SchedulerState` 層の性質として扱う | `repo_worker_cap_preserved`、`reload_rejects_shrink_below_busy` |
| 3 `stale_epoch_rejected` | `verify_fencing` と 2 つの `&mut` 入口について無条件に証明（プール不変を含む） | `stale_epoch_rejected`、`stale_epoch_rejected_complete`、`stale_epoch_rejected_update` |
| 4 `blocked_task_never_assigned` | `WellFormed` を仮定した状態の性質として証明（遷移側は #21） | `blocked_task_never_assigned` |
| 5 `poison_pill_escalated` | Merge Queue 脱落の失敗遷移 `apply_ejection_to_task` について、新しい試行回数を含めて証明。公開入口からの接続とハートビート側の `fault_worker_and_release` は #22 | `poison_pill_escalated` |
| 6 `issue_disjointness_preserved` | 未着手（#21。`normalize_issue_list` と `has_common_issue` の仕様が前提） | — |
| 7 `pr_uniqueness_preserved` | `link_pr_to_task` の拒否側を無条件に証明（プール不変を含む）。観測経路は #21 | `pr_uniqueness_rejects_link` |
| `WellFormed` の充足可能性 | `RepoPool::new` の初期状態と、`Assigned` タスク・有効リース・稼働スロットを持つ非空の具体例の両方で成り立つことを証明 | `wellFormed_new`、`wellFormed_witness` |
| `WellFormed` の遷移保存（到達可能性） | 未着手（基本遷移群は #21、複合 3 遷移と到達可能性は #22）。定理 1・2・4 の「任意の到達可能状態」はこの保存証明の完了が前提。Rust 側では同じ条件を `assert_well_formed` で検査し、公開遷移の無作為列（300 系列 × 120 歩）で反例がないことを確かめている | — |

`tools/syn-check/judge` の判定器証明（`SynCheckJudgeProofs/`）は 4 モジュールとも完了している。

## ゼロゲート 5 条件

1. **生成物ドリフト = 0**：`scripts/extract.sh --check` により、2 クレートの再抽出結果とコミット済みモデルの差分が 0。
2. **`lake build` 警告 = 0**：全ライブラリで `warningAsError := true` の下、警告 0・エラー 0 で通過。
3. **推移的な未解釈公理参照 = 0**：`AxiomAudit.lean` が、証明ディレクトリ配下の全ファイルが監査対象に import されていることを確かめたうえで、抽出モデル（モジュールごとに起点数の下限あり）の `.Insts.` 以外の全定義から依存を推移的にたどり、Aeneas が生成した `axiom` を含む標準 3 公理以外へ到達しないことを検査する。
4. **`sorry` / `admit` = 0**：手書き証明ファイルに `sorry` / `admit` と信頼を逃がす構文（`native_decide`、修飾子や同じ行の前置きに関係なく `axiom` / `opaque` 宣言、`set_option linter.* false` など）が 0 件。`scripts/check_forbidden.py` がコメントと文字列リテラルを除いて照合し、ファイルを読めない場合は 0 件と見なさず失敗する。
5. **標準 3 公理のみ**：証明モジュールで定義された全定数（`private` を含む）を、`AxiomAudit` 独自の推移的走査で検査し、依存公理が `{propext, Classical.choice, Quot.sound}` の部分集合であることを確かめる。これとは別に、必須定理（`requiredTheorems` に列挙）だけは、定理（`theorem`）として宣言されていることと、`Lean.collectAxioms`（`#print axioms` と同じ走査）でも標準 3 公理のみであることを個別に検査する。補助補題など必須定理以外の定数は独自走査だけで検査し、2 つの走査結果の突き合わせは行わない。

## 実行方法

ローカル実行はホスト全体の Lean 同時 1 本制約を守るため、必ず `heavy-queue run --kind lean` 経由で実行する（各スクリプトは未ラップ時に自動で `heavy-queue run --kind lean` へ委譲する）。`.aeneas/backends/lean` の中では `lake` を実行しない（共有インストールへ依存パッケージが展開されるため）。

```sh
# 再抽出（WorkstealDomain.lean と SynCheckJudge.lean を更新）
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/extract.sh

# ゼロゲート 5 条件の一括検証
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/verify.sh
```

`scripts/check_pr.sh` の [9/9] は、次のいずれかに当てはまる場合に `verify.sh` を実行する（Aeneas・Charon・elan などの Lean ツールが必要になる）。どれにも当てはまらない場合だけスキップする。

- `origin/main` とのマージベースを求められない場合（安全側で実行する）。
- マージベースからの差分（コミット済み・未コミットを問わない）が監視対象パスに及ぶ場合。
- 監視対象パスに未追跡ファイルがある場合（Git の `status.showUntrackedFiles` 設定に関係なく検出する）。

監視対象パスは `crates/worksteal-domain`、`tools/syn-check/judge`、`verification/lean-aeneas`、`Cargo.toml`、`Cargo.lock`、`tools/syn-check/Cargo.toml`、`tools/syn-check/Cargo.lock`、`.github/workflows/ci.yml` である。Git の検査そのものが失敗した場合は、変更なしと見なさずに `check_pr.sh` を失敗させる。
