# 仕様側 Lean 4 / Veil 検証環境（`verification/lean-veil/`）

本ディレクトリは、Quint 形式仕様（[verification/quint/worksteal.qnt](../quint/worksteal.qnt)）を対象とする仕様側 Lean 4（Veil）検証のための隔離環境である。

## 1. 環境完全分離方針（Veil vs Aeneas）

`AGENTS.md` 第 4 章および [docs/spec/srs.md](../../docs/spec/srs.md) 第 7 章に従い、仕様側 Lean（Veil）と将来の実装側 Lean（Aeneas：`verification/lean-aeneas/`）は以下の 4 要素を完全に分離する。

| 分離軸 | 仕様側 Lean（Veil） | 実装側 Lean（Aeneas・将来段） |
| --- | --- | --- |
| ディレクトリ | `verification/lean-veil/` | `verification/lean-aeneas/` |
| `lean-toolchain` | [lean-toolchain](lean-toolchain)（`leanprover/lean4:v4.35.0`） | Aeneas 要求バージョンを独立管理 |
| `lakefile` | Veil ワークスペース独立管理 | Charon / Aeneas 抽出物用独立管理 |
| CI ジョブ | 仕様検証系ジョブとして独立運用 | 実装証明系ジョブとして独立運用 |

## 2. Veil 検証結果の表記規則（12/07 規約）

Veil 系の検証結果を文書・PR・報告へ記載する際は、以下の区別を厳守する。

1. **`--backend veil`（`#model_check compiled`）**：Lean カーネル未検証の **全状態検査** であり、「Lean 証明済み」とは書かない。
2. **`--inductive-invariant`**：**SMT ソルバー信頼証明** である（SMT ソルバーが TCB に含まれる）。
3. **Lean カーネル検証済み証明**：**`--proofs`** および **`#updr`** のみを「Lean カーネル検証済み証明」と表記する。
4. **対象境界の明示**：Veil 系のいずれの結果も、検証対象は **Quint 仕様自体（`.qnt` パス・対象コミット SHA・不変条件名）** であり、「Rust 実装の証明」とは絶対に表記しない。
5. **予約語衝突回避**：Veil 変換時の予約語衝突を防ぐため、`verification/quint/` 配下の全 `.qnt` ファイルでは識別子名 `invariant` を使用せず、`inv` および `*Inv` を使用する。

## 3. ローカル環境での疎通状況と実行規約

- **現行ローカル `quint` CLI の実測状況**：
  - `quint --version` は `0.32.0` であり、`quint verify --help` で選択可能な `--backend` は `apalache` と `tlc` のみ（`--backend veil` オプションは未搭載）。
  - ローカルの `~/.quint/veil/` 配下には `leanprover/lean4:v4.35.0` の Veil 用 Lean 4 ワークスペースが構築済みであることを確認済み（本ディレクトリの [lean-toolchain](lean-toolchain) も同一バージョンへ整合）。
- **実行時の `heavy-queue` 必須化**：
  - Veil 変換後の Lean 4 ビルド・検査（`lake build` 等）および Veil 対応 Quint CLI を実行する場合は、ホスト全体の Lean 同時ビルド上限（同時 1 本）を守るため、必ず以下経由で実行する。
    ```sh
    /Users/j5ik2o/.local/bin/heavy-queue run --kind lean -- <コマンド>
    ```
- **現在の位置付けと限界**：
  - 本段（段 1a）では `quint` `0.32.0` 環境制約により `--backend veil` の自動実行は未実施であり、環境分離構成（`lean-toolchain`・表記規則・予約語衝突回避済みの `.qnt` 仕様）を先行確立した。Veil 対応バックエンドが利用可能になった時点で、同一 `.qnt` 仕様に対して `heavy-queue run --kind lean` 経由で `#model_check compiled`／`--inductive-invariant`／`--proofs`・`#updr` を段階実行する。
