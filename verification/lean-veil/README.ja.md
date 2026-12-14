# 仕様側 Lean 4 / Veil 検証環境（`verification/lean-veil/`）

> 言語: [English](README.md) | **日本語**
>
> 本書は英語正本（[README.md](README.md)）の日本語訳である。両版に差異がある場合は、英語正本である [README.md](README.md) を優先する。

本ディレクトリは、Quint 形式仕様（[verification/quint/worksteal.qnt](../quint/worksteal.qnt)）および有界検証モジュール（[verification/quint/worksteal_bounded.qnt](../quint/worksteal_bounded.qnt)）を対象とする仕様側 Lean 4（Veil）検証のための隔離環境である。

## 1. 環境完全分離方針（Veil vs Aeneas）

[AGENTS.md](../../AGENTS.md) 第 4 章および [docs/spec/srs.md](../../docs/spec/srs.md) 第 7 章に従い、仕様側 Lean（Veil）と実装側 Lean（Aeneas：`verification/lean-aeneas/`）は以下の 4 軸を完全に分離する。

| 分離軸 | 仕様側 Lean（Veil） | 実装側 Lean（Aeneas） |
| --- | --- | --- |
| ディレクトリ | `verification/lean-veil/` | `verification/lean-aeneas/` |
| `lean-toolchain` | [lean-toolchain](lean-toolchain)（`leanprover/lean4:v4.35.0`） | Aeneas 要求バージョンを独立管理 |
| `lakefile` | Veil ワークスペース独立管理 | Charon / Aeneas 抽出物用独立管理 |
| CI ジョブ | 仕様検証系ジョブとして独立運用 | 実装証明系ジョブとして独立運用 |

## 2. Veil 検証結果の表記規則

Veil 系の検証結果を文書・PR・報告へ記載する際は、以下の区別を厳守する。

1. **`--backend veil`（`#model_check compiled`）**：Lean カーネル未検証の **全状態検査** であり、「Lean 検証済み証明」とは書かない。
2. **`--inductive-invariant`**：**SMT ソルバー信頼証明** である（SMT ソルバーが TCB に含まれる）。
3. **Lean カーネル検証済み証明**：**`--proofs`** および **`#updr`** のみを「Lean カーネル検証済み証明」と表記する。
4. **対象境界の明示**：Veil 系のいずれの結果も、検証対象は **Quint 仕様自体（`.qnt` パス・対象コミット SHA・不変条件名）** であり、「Rust 実装の証明」とは絶対に表記しない。
5. **予約語衝突回避**：Veil 変換時の予約語衝突を防ぐため、`verification/quint/` 配下の全 `.qnt` ファイルでは識別子名 `invariant` を使用せず、`inv` および `*Inv` を使用する。

## 3. ツール要件・実行規約・実測結果

### 3.1 ツール要件と `heavy-queue` 実行規約

- 必要ツール：`quint >= 0.35.0`（`--backend veil`・`--inductive-invariant`・`--proofs`・`--synthesize-invariant` 対応）および [lean-toolchain](lean-toolchain) に整合する Lean 4（`v4.35.0`、`elan` 管理）。
- Veil 変換および Lean 4 ビルド・検査を実行する際は、ホスト全体の Lean 同時ビルド上限（同時 1 本）を守るため、必ず `heavy-queue` 経由で実行する。
  ```sh
  heavy-queue run --kind lean -- quint verify --backend=veil --invariant=inv verification/quint/worksteal_bounded.qnt
  ```

### 3.2 実測結果（`quint 0.35.0` / Lean `v4.35.0`）

- **検証種別**：`--backend veil`（`#model_check compiled`）による **Lean カーネル未検証の全状態検査**（Lean カーネル検証済み証明および Rust 実装の証明ではない）。
- **検証対象**：[verification/quint/worksteal_bounded.qnt](../quint/worksteal_bounded.qnt) の合成不変条件 `inv`（12 不変条件すべてを包含）。
- **実測値**：`[Veil] Explored 58260880 states.` / `[ok] No violation found (222311ms)`（約 222.3 秒・58,260,880 状態を完全探索し違反 0 件）。
- **今後の拡張**：無界ドメインに対する `--inductive-invariant`（SMT ソルバー信頼証明）および `--proofs` / `#updr`（Lean カーネル検証済み証明）は、仕様の確定後に本隔離環境上で段階的に追加する。
