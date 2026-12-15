# worksteal

> 言語: [English](README.md) | **日本語**

Orca マルチエージェント開発基盤および GitHub Merge Queue 上で稼働する、ワークスティーリング型タスクディスパッチャ兼ワーカープール調停システムです。

本リポジトリでは、Rust ワークスペース（`crates/`）、clean-room Quint 形式仕様（`verification/quint/`）、`worksteal-domain` および `tools/syn-check/judge` に対する実装側 Lean 4 証明（`verification/lean-aeneas/`）、仕様側 Veil 隔離検証環境（`verification/lean-veil/`：現行は `--backend veil` / `#model_check compiled` による Lean カーネル未検証の全状態検査を実施しており、Lean カーネル検証済み証明は将来の拡張予定）、および独立 `syn` AST リンタ（`tools/syn-check/`）を含む順方向形式検証パイプラインを実装・検証しています。

## 設計上の主な特徴

- **マルチリポジトリ分離とホスト資源保護**：1 デーモンで複数リポジトリの `RepoPool` を独立管理しつつ、ホスト横断の資源上限（`kern.num_files`、同時 Lean ビルド数、同時 Apalache 実行数）を強制します。
- **2 層キューと決定論的スティーリング**：ワーカー固有の `LocalDeque` とリポジトリ共有の 4 段階優先キュー（`MergeQueueRecovery` → `StalePrRecovery` → `BugFirst` → `Normal`）を備え、Merge Queue 投入時点で担当ワーカーを即座に解放し、脱落 PR や停止ワーカーの残タスクを最優先で引き継ぎます。
- **複合ハートビートとスプリットブレイン防止**：Orca 状態・作業ツリー内プロセス・`heavy-queue` 実行を組み合わせた複合ハートビートと、単調増加フェンシングトークン（`FencingEpoch`）および旧ワーカー中断通知の二段守りで二重割当と遅延書き込みを防ぎます。
- **非破壊・安全網・Fail-First**：`--dry-run`、即時 `pause`/`resume`、未 push ローカル差分の保全、禁止操作 5 領域の無条件 `Escalated`、および `worksteal.yaml` の起動時 Fail-First 検証と再読込の原子的維持を備えます。

## 順方向形式検証パイプライン

```text
SRS / EARS (docs/spec/srs.md)
  -> Gherkin 受け入れシナリオ (features/*.feature)
    -> clean-room Quint 形式仕様 (Apalache / TLC / Veil -> Lean 4)
      -> Functional Core (worksteal-domain: 純粋 Rust -> Charon / Aeneas -> Lean 4 7 定理)
      -> Imperative Shell (worksteal-runtime / worksteal-cli: ITF 1:1 MBT / 境界 PBT / syn AST リンタ)
```

## ディレクトリ構成

| パス | 役割 |
| --- | --- |
| [docs/spec/srs.md](docs/spec/srs.md) | ソフトウェア要求仕様書（ISO/IEC/IEEE 29148-2018 / EARS 5 定型） |
| [features/](features/) | Gherkin 受け入れシナリオ（`@SC-*` / `@REQ-WS-*` 双方向追跡） |
| [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md) | ドメインモデル・クレート境界・Lean 4 7 定理・MBT/PBT・AST リンタ設計 |
| [docs/design/config-schema.md](docs/design/config-schema.md) | `worksteal.yaml` 設定スキーマ仕様・起動時／再読込エラー仕様・PBT クラス |
| [docs/design/license-and-copyleft-policy.ja.md](docs/design/license-and-copyleft-policy.ja.md) | コピーレフト混入防止ガイドライン・`cargo-deny` 設定方針 |
| [crates/](crates/) | Rust ワークスペース（`worksteal-domain` Functional Core、`worksteal-runtime` Imperative Shell、`worksteal-cli`） |
| [verification/quint/](verification/quint/) | clean-room Quint 仕様、受け入れテスト、ミュータント仕様、ITF MBT コーパス |
| [verification/lean-aeneas/](verification/lean-aeneas/) | 実装側 Lean 4 証明環境（Charon / Aeneas 抽出およびゼロゲート検証） |
| [verification/lean-veil/](verification/lean-veil/) | 仕様側 Lean 4（Veil）隔離検証環境 |
| [tools/syn-check/](tools/syn-check/) | 独立 `syn` AST リンタおよび形式検証済み純粋判定器（`tools/syn-check/judge`） |
| [deny.toml](deny.toml) | `cargo-deny 0.20.2` 準拠の依存ライセンス・禁止クレート・ソース検査設定 |
| [scripts/check_docs_consistency.py](scripts/check_docs_consistency.py) | 文書・仕様・Gherkin・YAML・Markdown リンク・日英対訳の決定論的整合チェッカ |
| [scripts/check_pr.sh](scripts/check_pr.sh) | ローカル統一検証スクリプト（文書・整形・`cargo-deny`・clippy・テスト・`syn-check`・`aislop`・Lean） |
| [.github/workflows/ci.yml](.github/workflows/ci.yml) | CI ワークフロー（`pull_request` / `merge_group` / `push` 対応、`CI Gate` / `Lean Verify Gate`） |
| [.github/workflows/cargo-deny.yml](.github/workflows/cargo-deny.yml) | `cargo-deny` 依存・ライセンス検査ワークフロー（依存変更・週次定期・手動で起動、必須ゲート独立） |
| [AGENTS.ja.md](AGENTS.ja.md) | リポジトリ固有の永続運用規約（開発・レビュー参加時の必読文書） |

## インストール

前提条件：

- Rust 1.89 以降（`edition = "2024"` および依存クレートの MSRV）
- C コンパイラ（`cc` / `clang` / `gcc`、`rusqlite` のバンドル SQLite ビルドに必要。システムの `libsqlite3` は不要）

Git リポジトリから `cargo install` で `worksteal` バイナリを導入できます。

```sh
cargo install --locked --git https://github.com/ideo-plus/worksteal worksteal
```

インストール確認：

```sh
worksteal --version
worksteal --help
```

`worksteal --version` はバージョンを出し、git のチェックアウトからのビルド（`cargo install --git` と `--path` を含む）では、ビルド元のコミット 12 文字を `worksteal 0.1.0 (d745c527ac2a)` のように添える（未コミットの変更があったときは `-dirty` が付く）。

## ローカル整合チェック

Python 3 および PyYAML を導入した環境で実行します。

```sh
python3 -m pip install pyyaml
python3 -B scripts/check_docs_consistency.py
python3 -B -m unittest discover -s scripts/tests -t scripts
```

ローカル統一 PR ゲートを実行する場合（ローカルでも CI と同様に `aislop` 検査を実行するには事前に `npm ci` が必要です。`node_modules/aislop` が未導入の場合、`scripts/check_pr.sh` は `aislop` 段を省略して続行します）：

```sh
npm ci
bash scripts/check_pr.sh
```

なお、`scripts/check_pr.sh` には Quint 仕様検査は含まれません。CI の `Quint Specification Check` と同等の検証（`quint typecheck`・`quint test`・`quint run`・ミュータント検査・ITF コーパスドリフト検査）をローカルで実行するには、`npm ci` のうえで [.github/workflows/ci.yml](.github/workflows/ci.yml) の手順に従い以下を実行します：

```sh
python3 scripts/gen_mbt_corpus.py --quint node_modules/.bin/quint --check
python3 scripts/gen_shell_itf_corpus.py --quint node_modules/.bin/quint --check
npx quint run --max-steps=20 --max-samples=2000 --invariant=inv verification/quint/shell_delivery_stop/shell_delivery_stop.qnt
npx quint typecheck verification/quint/worksteal.qnt
npx quint test verification/quint/worksteal_tests.qnt
```
