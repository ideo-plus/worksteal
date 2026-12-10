# `worksteal` リポジトリ必読規約（AGENTS.md）

本ファイルは `ideo-plus/worksteal` に固有の永続規約をまとめる。詳細仕様は各正本文書を参照する。

## 正本文書

- 要求仕様書（SRS / EARS）：[docs/spec/srs.md](docs/spec/srs.md)
- 受け入れシナリオ（Gherkin）：[features/](features/)
- ドメインモデル・クレート境界・形式検証設計：[docs/design/domain-and-crates.md](docs/design/domain-and-crates.md)
- YAML 設定スキーマ仕様：[docs/design/config-schema.md](docs/design/config-schema.md)
- 文書・仕様整合チェッカ：[scripts/check_docs_consistency.py](scripts/check_docs_consistency.py)
- ローカル統一検証スクリプト：[scripts/check_pr.sh](scripts/check_pr.sh)
- 独立 AST リンタ：`tools/syn-check`（純粋判定器：`tools/syn-check/judge`）

## 1. プロジェクト概要と順方向検証パイプライン

`worksteal` は、Orca マルチエージェント基盤および GitHub Merge Queue 上で稼働するワークスティーリング型タスクディスパッチャ兼ワーカープール調停システムである。以下の順方向パイプラインで開発・検証を進める。

1. **要求・受け入れ仕様**：SRS（EARS 5 定型）と Gherkin シナリオを一次正本として確定する。
2. **形式仕様（clean-room Quint）**：実装を参照せず、SRS と Gherkin のみから並行状態遷移モデル（`.qnt`）を構築・検査する。
3. **Functional Core（`worksteal-domain`）**：I/O・ロック・内部可変性・`unsafe`・浮動小数点・文字列型を排除した純粋 Rust で実装し、Charon / Aeneas を介して Lean 4 で 7 定理を証明する。
4. **Imperative Shell（`worksteal-runtime` / `worksteal-cli` / `worksteal-lint`）**：Quint ITF 1:1 MBT リプレイ、境界 PBT、および `syn` AST リンタで検証する。

## 2. Issue・PR 規約

- **全日本語**：Issue・PR のタイトル、本文、見出し、レビューコメント、返信はすべて日本語で記述する（コード識別子・コマンド・出力・URL・原文引用は元の表記を保つ）。
- **Issue なし PR 禁止**：すべての PR は対応する Issue（`Closes #<N>` / `Refs #<N>`）に紐づける。
- **親子 Issue は Sub-issues API**：親子関係を持つ Issue は本文リンクだけにせず、GitHub Sub-issues API で親 Issue の sub-issue として登録する。
- **後方互換コード 0 行**：未リリース段階のため、旧仕様や過渡期のための互換レイヤ・フォールバック分岐を残さない。
- **一時物のコミット禁止**：移行メモ、作業日誌、一時レビューログ、実験用スクラッチファイルをリポジトリに残さない。
- **決定論的検査の先行確認**：文書・仕様を変更した場合は `python3 scripts/check_docs_consistency.py`、Rust コード・リンタ・CI を変更した場合は `bash scripts/check_pr.sh` の通過を確認してから push する。
- **`syn-check` 抑制コメント禁止**：`crates/` 配下に `// syn-check: ...` 等の抑制コメントを書かない（`scripts/check_pr.sh` および CI の `syn-check` ジョブで 1 件でもあれば即失敗する）。違反は構造側を修正して解消する。

## 3. 仕様汚染防止と空虚仕様防止 4 条件

- **仕様汚染防止（clean-room 原則）**：`verification/quint/` の Quint 仕様は [docs/spec/srs.md](docs/spec/srs.md) と [features/](features/) のみから記述する。Rust 実装から逆算して仕様を書かない。
- **空虚仕様防止 4 条件**：Quint 仕様は以下 4 条件をすべて満たさなければならない。
  1. 意図的に不変条件を破るミュータント仕様でモデル検査が `[violation]` を返すこと。
  2. 定義したすべての action に到達可能であり、Gherkin シナリオを `quint test` で再生できること。
  3. Quint の状態変数・action と `worksteal-domain` の型・関数の対応表を維持すること。
  4. Apalache / TLC の探索範囲上限（ステップ数・有限定数）とその外側の限界を明記すること。

## 4. Lean 4 環境分離とゼロゲート

- **環境完全分離**：仕様側 Lean（Veil：`verification/lean-veil/`）と実装側 Lean（Aeneas：`verification/lean-aeneas/`）はディレクトリ、`lean-toolchain`、`lakefile`、CI ジョブを完全に分離する（詳細は [docs/design/domain-and-crates.md](docs/design/domain-and-crates.md) 第 3 章）。
- **ゼロゲート 5 条件**：Lean 4 証明（`worksteal-domain` と `tools/syn-check/judge`）は以下すべてを 0 違反で通過させる（`verification/lean-aeneas/scripts/verify.sh`、CI `Lean Verify Gate`）。
  1. `sorry` / `admit` = 0
  2. 依存公理は標準 3 公理（`propext`, `Classical.choice`, `Quot.sound`）のみ
  3. Charon / Aeneas 再抽出結果との生成物ドリフト = 0
  4. `lake build` 警告 = 0
  5. 抽出モデルの `.Insts.` 以外の定義から未解釈公理への推移的な参照 = 0

## 5. Review Thread Resolution（RTR）運用

- PR の必須チェックとして [.github/workflows/review-thread-resolution.yml](.github/workflows/review-thread-resolution.yml) が未解決・非陳腐化レビュースレッド 0 件を検査する（`merge_group` にも対応）。
- 指摘対応の順序は **直す → 検査 → push → スレッドへ根拠・修正内容を返信して解決 → RTR チェックを再評価** とする。
- スレッドの解決操作だけでは GitHub Actions の再評価イベントが発火しない。PR 上の失敗した必須チェックを最新 head SHA で更新するには失敗した `pull_request` 実行を `gh run rerun <run_id>` で再実行し、独立した手動検証が必要な場合は `gh workflow run review-thread-resolution.yml -f pr_number=<PR番号>` を実行する。
- ボットのコメントを削除して関門を回避しない。

## 6. 秘密情報非露出と Fail-First

- **秘密情報非露出**：トークン、Webhook 共有シークレット、SSH 鍵、資格情報はリポジトリ・設定ファイル・メトリクス・ログへ一切平文出力しない。設定では環境変数名参照のみを許可する。
- **Fail-First**：設定違反（未知キー、型不一致、範囲外値、重複定義、禁止モデル交差）、旧 `FencingEpoch`、破壊的操作要求、および検査不能な作業ツリー状態は、暗黙補完や黙殺を行わず即座に拒否または `Escalated` へ倒す。
