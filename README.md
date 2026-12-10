# worksteal

Orca マルチエージェント開発基盤および GitHub Merge Queue 上で稼働する、ワークスティーリング型タスクディスパッチャ兼ワーカープール調停システムです。

Rust（Functional Core / Imperative Shell）で実装し、Quint + モデルベーステスト（MBT）・プロパティベーステスト（PBT）・Lean 4 定理証明・独自 AST リンタによる順方向形式検証パイプラインを採用しています。

## 主な特徴

- **マルチリポジトリ分離とホスト資源保護**：1 デーモンで複数リポジトリの `RepoPool` を独立管理しつつ、ホスト横断の資源上限（`kern.num_files`、同時 Lean ビルド数、同時 Apalache 実行数）を強制します。
- **2 層キューと決定論的スティーリング**：ワーカー固有の `LocalDeque` とリポジトリ共有の 4 段階優先キュー（`MergeQueueRecovery` → `StalePrRecovery` → `BugFirst` → `Normal`）を備え、Merge Queue 投入時点で担当ワーカーを即座に解放し、脱落 PR や停止ワーカーの残タスクを最優先で引き継ぎます。
- **複合ハートビートとスプリットブレイン防止**：Orca 状態・作業ツリー内プロセス・`heavy-queue` 実行を組み合わせた複合ハートビートと、単調増加フェンシングトークン（`FencingEpoch`）および旧ワーカー中断通知の二段守りで二重割当と遅延書き込みを防ぎます。
- **非破壊・安全網・Fail-First**：`--dry-run`、即時 `pause`/`resume`、未 push ローカル差分の保全、禁止操作 5 領域の無条件 `Escalated`、および `worksteal.yaml` の起動時 Fail-First 検証と再読込の原子的維持を備えます。

## 順方向形式検証パイプライン

```text
SRS / EARS (docs/spec/srs.md)
  -> Gherkin 受け入れシナリオ (features/*.feature)
    -> clean-room Quint 形式仕様 (Apalache / TLC / Veil -> Lean 4)
      -> Functional Core (worksteal-domain: 純粋 Rust -> Charon / Aeneas -> Lean 4 5 定理)
      -> Imperative Shell (worksteal-runtime / worksteal-cli: ITF 1:1 MBT / 境界 PBT / syn AST リンタ)
```

## ディレクトリ構成

| パス | 役割 |
| --- | --- |
| [docs/spec/srs.md](docs/spec/srs.md) | ソフトウェア要求仕様書（ISO/IEC/IEEE 29148-2018 / EARS 5 定型） |
| [features/](features/) | Gherkin 受け入れシナリオ（`@SC-*` / `@REQ-WS-*` 双方向追跡） |
| [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md) | ドメインモデル・クレート境界・Lean 4 5 定理・MBT/PBT・AST リンタ設計 |
| [docs/design/config-schema.md](docs/design/config-schema.md) | `worksteal.yaml` 設定スキーマ仕様・起動時／再読込エラー仕様・PBT クラス |
| [scripts/check_docs_consistency.py](scripts/check_docs_consistency.py) | 文書・仕様・Gherkin・YAML・Markdown リンクの決定論的整合チェッカ |
| [.github/workflows/ci.yml](.github/workflows/ci.yml) | CI ワークフロー（`pull_request` / `merge_group` / `push` 対応） |
| [.github/workflows/review-thread-resolution.yml](.github/workflows/review-thread-resolution.yml) | 未解決レビュースレッド 0 件検証ワークフロー |
| [AGENTS.md](AGENTS.md) | リポジトリ固有の永続運用規約（開発・レビュー参加時の必読文書） |

## ローカル整合チェック

```sh
python3 scripts/check_docs_consistency.py
```
