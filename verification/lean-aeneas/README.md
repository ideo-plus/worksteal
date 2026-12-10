# `verification/lean-aeneas`（実装側 Lean 4 / Charon・Aeneas 検証環境）

本ディレクトリは、`crates/worksteal-domain`（Functional Core）と `tools/syn-check/judge`（`syn-check` の純粋判定器）を Charon / Aeneas により Lean 4 へ自動抽出し、ゼロゲート 5 条件の下で定理証明を行う独立 Lean 4 プロジェクトである。

## 4 軸完全分離（`verification/lean-veil/` との独立性）

- **ディレクトリ**：`verification/lean-aeneas/`（`verification/lean-veil/` とは完全分離）
- **`lean-toolchain`**：`leanprover/lean4:v4.36.0`（Aeneas バックエンド準拠、`lean-veil` の `v4.35.0` と独立）
- **`lakefile.lean`**：Aeneas Lean ライブラリ（`.aeneas/backends/lean`）のみを参照し、`heavyQueueGuard` によりローカルでのキュー外 `lake build` を防止
- **CI ジョブ**：`.github/workflows/ci.yml` の `Lean 4 Aeneas Zero Gates`（キャッシュキー接頭辞 `lean-aeneas-*`）と、その結果を必ず報告する `Lean Verify Gate`。Veil 系のジョブ・キャッシュとは共有しない
- **Aeneas の版**：[aeneas-version](aeneas-version) の 1 ファイルを正本とし、CI はこの版のリリース資産（実行ファイルと Linux 向けビルド済み Lean ライブラリ）を取得する

## 構成

| パス | 内容 |
| --- | --- |
| `WorkstealDomain.lean` / `SynCheckJudge.lean` | Charon / Aeneas の生成物（手で編集しない） |
| `WorkstealDomainProofs/` | `worksteal-domain` の不変条件 `WellFormed` と 7 定理の証明（責務ごとにモジュール分割） |
| `SynCheckJudgeProofs/` | 判定器の閾値境界・単調性・判定表・層境界・ロック列走査の証明 |
| `AxiomAudit.lean` | 推移的な公理監査（抽出モデルと証明名前空間の全体を走査し、必須定理の存在も検査） |
| `scripts/extract.sh` | 2 クレートの再抽出（`--check` でドリフト検査） |
| `scripts/verify.sh` | ゼロゲート 5 条件の一括検証 |

## 証明の進捗（段 2c 時点）

| 定理 | 状態 | Lean 名 |
| --- | --- | --- |
| 1 `no_double_assignment` | `WellFormed` を仮定した状態の性質として証明 | `no_double_assignment`、`no_double_lease` |
| 2 `repo_worker_cap_preserved` | `busy_count` の仕様と稼働数未満への縮小の拒否は無条件、上限は `WellFormed` を仮定して証明 | `repo_worker_cap_preserved`、`reload_rejects_shrink_below_busy` |
| 3 `stale_epoch_rejected` | `verify_fencing` と 2 つの `&mut` 入口について無条件に証明（プール不変を含む） | `stale_epoch_rejected`、`stale_epoch_rejected_complete`、`stale_epoch_rejected_update` |
| 4 `blocked_task_never_assigned` | `WellFormed` を仮定した状態の性質として証明（遷移側は未着手） | `blocked_task_never_assigned` |
| 5 `poison_pill_escalated` | Merge Queue 脱落の失敗遷移 `apply_ejection_to_task` について証明。ハートビート側の `fault_worker_and_release` は未着手 | `poison_pill_escalated` |
| 6 `issue_disjointness_preserved` | 未着手（`normalize_issue_list` と `has_common_issue` の仕様が前提） | — |
| 7 `pr_uniqueness_preserved` | `link_pr_to_task` の拒否側を無条件に証明（プール不変を含む）。観測経路は未着手 | `pr_uniqueness_rejects_link` |
| `WellFormed` の初期状態 | `RepoPool::new` が `WellFormed` を満たすことを証明 | `wellFormed_new` |
| `WellFormed` の遷移保存（到達可能性） | 未着手。定理 1・2・4 の「任意の到達可能状態」はこの保存証明の完了が前提 | — |

`tools/syn-check/judge` の判定器証明（`SynCheckJudgeProofs/`）は 4 モジュールとも完了している。

## ゼロゲート 5 条件

1. **生成物ドリフト = 0**：`scripts/extract.sh --check` により、2 クレートの再抽出結果とコミット済みモデルの差分が 0。
2. **`lake build` 警告 = 0**：全ライブラリで `warningAsError := true` の下、警告 0・エラー 0 で通過。
3. **推移的な未解釈公理参照 = 0**：`AxiomAudit.lean` が抽出モデルの `.Insts.` 以外の全定義から依存を推移的にたどり、Aeneas が生成した `axiom` を含む標準 3 公理以外へ到達しないことを検査する。
4. **`sorry` / `admit` = 0**：証明ファイルに `sorry` / `admit` と信頼を逃がす構文（`native_decide`、`axiom` 宣言など）が 0 件。
5. **標準 3 公理のみ**：証明名前空間の全定理の依存公理が `{propext, Classical.choice, Quot.sound}` の部分集合で、必須定理がすべて存在する。

## 実行方法

ローカル実行はホスト全体の Lean 同時 1 本制約を守るため、必ず `heavy-queue run --kind lean` 経由で実行する（各スクリプトは未ラップ時に自動で `heavy-queue run --kind lean` へ委譲する）。`.aeneas/backends/lean` の中では `lake` を実行しない（共有インストールへ依存パッケージが展開されるため）。

```sh
# 再抽出（WorkstealDomain.lean と SynCheckJudge.lean を更新）
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/extract.sh

# ゼロゲート 5 条件の一括検証
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/verify.sh
```

`scripts/check_pr.sh` は、`origin/main` との差分が抽出入力または Lean 証明に及ぶ場合に限り `verify.sh` を実行する。
