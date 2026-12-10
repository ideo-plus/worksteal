# `verification/lean-aeneas`（実装側 Lean 4 / Charon・Aeneas 検証環境）

本ディレクトリは、`crates/worksteal-domain`（Functional Core）を Charon / Aeneas により Lean 4 へ自動抽出し、ゼロゲート 4 条件の下で定理証明を行う独立 Lean 4 プロジェクトである。

## 4 軸完全分離（`verification/lean-veil/` との独立性）

- **ディレクトリ**：`verification/lean-aeneas/`（`verification/lean-veil/` とは完全分離）
- **`lean-toolchain`**：`leanprover/lean4:v4.36.0`（Aeneas バックエンド準拠、`lean-veil` のツールチェインと独立）
- **`lakefile.lean`**：Aeneas Lean ライブラリ（`.aeneas/backends/lean`）のみを参照し、`heavyQueueGuard` によりローカルでのキュー外 `lake build` を防止
- **CI ジョブ**：`lean-veil` とは独立したジョブで実行する。CI 必須ゲートへの組み込みは段 2c（Issue #15「ゼロゲート CI 統合」）で行い、段 2b 時点では下記 `verify.sh` を `heavy-queue run --kind lean` 経由でローカル実行して PR に証跡を記録する

## ゼロゲート 4 条件

1. **生成物ドリフト = 0**：`scripts/extract.sh --check` により再抽出結果とコミット済み `WorkstealDomain.lean` の差分が 0。
2. **`lake build` 警告 = 0**：`warningAsError := true` 下で `lake build` が警告 0・エラー 0 で通過。
3. **`sorry` / `admit` = 0**：`WorkstealDomainProofs` 配下に `sorry` / `admit` が 0 件。
4. **標準 3 公理のみ**：`Axioms.lean` の `#print axioms` 出力が `{propext, Classical.choice, Quot.sound}` の部分集合のみ。

## 実行方法

ローカル実行はホスト全体の Lean 同時 1 本制約を守るため、必ず `heavy-queue run --kind lean` 経由で実行する（各スクリプトは未ラップ時に自動で `heavy-queue run --kind lean` へ委譲する）。

```sh
# 再抽出（WorkstealDomain.lean を更新）
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/extract.sh

# ゼロゲート 4 条件の一括検証（ドリフト 0・lake build 警告 0・sorry 0・標準 3 公理）
heavy-queue run --kind lean -- bash verification/lean-aeneas/scripts/verify.sh
```
