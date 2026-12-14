# コピーレフト混入防止・ライセンス遵守ガイドライン

> 言語: [English](license-and-copyleft-policy.md) | **日本語**

本書は `ideo-plus/worksteal` における GPL / AGPL / LGPL 等のコピーレフト混入防止方針および `cargo-deny` による依存ライセンス検査の運用手順を定める。

## 1. コーディングガイドライン（コピーレフト・出所不明コードの禁止）

1. **禁止対象ライセンス**：GPL、AGPL、LGPL などの強弱コピーレフトライセンス、およびライセンスや出所が不明なコードを本リポジトリへ取り込まない。
2. **クリーンルーム原則の適用範囲**：禁止対象は Rust の依存クレートに限らない。以下すべてをクリーンルーム原則の対象とする。
   - 外部リポジトリ・記事・QA サイトからのコード断片のコピー
   - 既存実装を読みながらの構造・アルゴリズムの参照移植
   - AI・コード生成器・マクロ展開ツール等による生成コード
   - 検証スクリプト、CI ワークフロー、補助ツール（`tools/syn-check` を含む）
3. **二重・三重ライセンスの扱い**：依存クレートが `MIT OR Apache-2.0 OR LGPL-2.1-or-later` のように選択可能な複合ライセンスを持つ場合、許可済みのパーミッシブライセンス（例：`MIT` または `Apache-2.0`）のみを選択して満たすときに限り受け入れる。コピーレフト側を `allow` に追加しない。
4. **例外追加の禁止**：既存の依存追加や更新でコピーレフトや未登録ライセンスが検出された場合、無断で `deny.toml` の `allow` や `exceptions` に追加せず、依存経路を調査して代替クレート選定またはオーナー判断を仰ぐ。

## 2. `cargo-deny` による依存・ライセンス検査

ルート直下の [deny.toml](../../deny.toml)（`cargo-deny 0.20.2` 準拠、`[graph] all-features = true`）を単一正本とし、ルートワークスペースおよび `tools/syn-check` の双方を検査する。

- **`[licenses]`**：`include-dev = true` により `dev-dependencies` のみから到達するクレートも含めて検査し、明示的 `allow` リスト方式でパーミッシブライセンス（`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `Unicode-3.0`）のみを許可する。コピーレフトライセンスは一切記載しない。`publish = false` のワークスペース内クレートのみ `[licenses.private] ignore = true` で除外する。
- **`[bans]`**：ワイルドカード依存を拒否（`wildcards = "deny"`、ワークスペース内 path 依存のみ `allow-wildcard-paths = true`）、重複バージョンは警告（`multiple-versions = "warn"`）とする。
- **`[sources]`**：`crates.io` 以外の未知レジストリおよび未知 Git ソースを拒否する（`unknown-registry = "deny"`, `unknown-git = "deny"`）。

### ローカル実行（オフライン・非コンパイル）

`scripts/check_pr.sh` の第 4 段として自動実行されるほか、単独でもオフラインで実行できる（ビルドを伴わず `Cargo.lock` とキャッシュ済みメタデータのみを検査する）。

```sh
cargo deny --offline --locked check licenses bans sources
cargo deny --offline --locked --workspace --config deny.toml --manifest-path tools/syn-check/Cargo.toml check licenses bans sources
```

CI では既存の必須ゲート（`CI Gate` / `Lean Verify Gate` / Merge Queue）へ影響させない独立ワークフロー [.github/workflows/cargo-deny.yml](../../.github/workflows/cargo-deny.yml) として分離し、依存マニフェスト・`Cargo.lock`・`deny.toml` 変更時（`pull_request` / `push` の `paths` 指定）、週次定期（`schedule`）、および手動実行（`workflow_dispatch`）で `cargo-deny@0.20.2` による同一検査を行う（関係のない PR ごとには走らせない）。
