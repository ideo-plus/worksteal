# worksteal

Orca マルチエージェント開発基盤および GitHub Merge Queue 上で稼働する、ワークスティーリング型タスクディスパッチャ兼ワーカープール調停システムです。

現在は **段 0（要求仕様・設計確定）および段 1b（CI・運用基盤整備）** の段階であり、Rust クレートおよび Quint / Lean 4 成果物は今後、順方向形式検証パイプラインに沿って段階的に実装・検証します。

## 設計上の主な特徴（計画）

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
| [docs/design/license-and-copyleft-policy.md](docs/design/license-and-copyleft-policy.md) | GPL 混入防止ガイドライン・`cargo-deny` 設定方針・SCANOSS 手動スキャン手順 |
| [deny.toml](deny.toml) | `cargo-deny 0.20.2` 準拠の依存ライセンス・禁止クレート・ソース検査設定 |
| [scripts/check_docs_consistency.py](scripts/check_docs_consistency.py) | 文書・仕様・Gherkin・YAML・Markdown リンクの決定論的整合チェッカ |
| [.github/workflows/ci.yml](.github/workflows/ci.yml) | CI ワークフロー（`pull_request` / `merge_group` / `push` 対応、`CI Gate` / `Lean Verify Gate`） |
| [.github/workflows/cargo-deny.yml](.github/workflows/cargo-deny.yml) | `cargo-deny` 依存・ライセンス検査ワークフロー（依存変更・週次定期・手動で起動、必須ゲート独立） |
| [.github/workflows/scanoss.yml](.github/workflows/scanoss.yml) | SCANOSS コピーレフト断片スキャンワークフロー（関係ファイル変更・週次定期・手動で起動、必須ゲート独立） |
| [AGENTS.md](AGENTS.md) | リポジトリ固有の永続運用規約（開発・レビュー参加時の必読文書） |

## ローカル整合チェック

Python 3 および PyYAML を導入した環境で実行します。

```sh
python3 -m pip install pyyaml
python3 scripts/check_docs_consistency.py
```
