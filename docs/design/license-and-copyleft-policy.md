# コピーレフト混入防止・ライセンス遵守ガイドライン

本書は `ideo-plus/worksteal` における GPL / AGPL / LGPL 等のコピーレフト混入防止方針、`cargo-deny` による依存ライセンス検査、および SCANOSS によるコード断片スキャンの運用手順を定める。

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

- **`[licenses]`**：明示的 `allow` リスト方式とし、パーミッシブライセンス（`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `Unicode-3.0`）のみを許可する。コピーレフトライセンスは一切記載しない。`publish = false` のワークスペース内クレートのみ `[licenses.private] ignore = true` で除外する。
- **`[bans]`**：ワイルドカード依存を拒否（`wildcards = "deny"`、ワークスペース内 path 依存のみ `allow-wildcard-paths = true`）、重複バージョンは警告（`multiple-versions = "warn"`）とする。
- **`[sources]`**：`crates.io` 以外の未知レジストリおよび未知 Git ソースを拒否する（`unknown-registry = "deny"`, `unknown-git = "deny"`）。

### ローカル実行（オフライン・非コンパイル）

`scripts/check_pr.sh` の第 4 段として自動実行されるほか、単独でもオフラインで実行できる（ビルドを伴わず `Cargo.lock` とキャッシュ済みメタデータのみを検査する）。

```sh
cargo deny --offline --locked check licenses bans sources
cargo deny --offline --locked --workspace --config deny.toml --manifest-path tools/syn-check/Cargo.toml check licenses bans sources
```

CI では既存の必須ゲート（`CI Gate` / `Lean Verify Gate` / Merge Queue）へ影響させない独立ワークフロー [.github/workflows/cargo-deny.yml](../../.github/workflows/cargo-deny.yml) として分離し、依存マニフェスト・`Cargo.lock`・`deny.toml` 変更時（`pull_request` / `push` の `paths` 指定）、週次定期（`schedule`）、および手動実行（`workflow_dispatch`）で `cargo-deny@0.20.2` による同一検査を行う（関係のない PR ごとには走らせない）。

## 3. SCANOSS によるコード断片スキャン

`cargo-deny` は依存マニフェスト（`Cargo.toml` / `Cargo.lock`）のライセンス宣言を検査するが、ソースファイル内へのコピーレフト断片の混入は検知できない。これを補うため、SCANOSS を併用する。

### CI ワークフロー（独立実行）

[.github/workflows/scanoss.yml](../../.github/workflows/scanoss.yml) で `scanoss/gha-code-scan@v1` を実行する。

- **トリガ**：関係ファイル変更時のみ起動する `pull_request`（`main` 向け、`paths`: `crates/**`, `tools/syn-check/**`, `scripts/**`, `verification/**`, `scanoss.json`, `.github/workflows/scanoss.yml`）、同 `paths` の `push`（`main`）、週次定期（`schedule`）、および手動実行（`workflow_dispatch`）。文書のみの変更など関係のない PR ごとには走らせない。
- **API 接続先**：API キー不要の公開 OSSKB 無料枠（`policies: copyleft`）
- **必須ゲートからの分離**：既存の必須チェック `CI Gate` / `Lean Verify Gate` / Merge Queue とは別ワークフローとして独立させている。外部 API 障害や初期誤検知によって GitHub Merge Queue が停止する事態を防ぎつつ、コピーレフト検知結果を可視化するためである。
- **権限と fork PR 対策**：`scanoss/gha-code-scan@v1` が PR コメント・チェックラン出力に要求する公式必要 4 権限（`contents: read`、`pull-requests: write`、`checks: write`、`actions: read`）のみを付与する。fork PR では書き込み権限が付与できず 403 になり得るため、ジョブ条件に `if: github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository` を設定して同一リポジトリ PR のみに限定する。

### 送信データの特性とオフライン分離の理由

- **暗号指紋（WFP）のみ送信**：SCANOSS はソースコード本文を外部へ送信せず、Winnowing アルゴリズムで算出した暗号指紋（`.wfp`）のみを OSSKB へ照合する。
- **`scripts/check_pr.sh` へ組み込まない理由**：`scripts/check_pr.sh` はオフライン・決定論的実行を前提としており、外部 API（OSSKB）へのネットワーク接続やレート制限の影響を受けないよう分離している。

### ローカル手動スキャン手順（`scanoss-py`）

大きなコード追加や外部仕様からの新規実装後にローカルから任意確認したい場合は、`scanoss-py` を用いる。ネットワーク接続が発生するため、明示的な許可がある環境・タイミングでのみ実行する。

```sh
# 1. リポジトリ外の一時ディレクトリに隔離環境を作り scanoss を導入する
#    （リポジトリ配下へ venv を置くと venv 内の依存パッケージがスキャン対象に巻き込まれるため避ける）
venv_dir="$(mktemp -d)"
out_file="$(mktemp /tmp/worksteal-scanoss.XXXXXX.json)"
trap 'rm -rf "${venv_dir}" "${out_file}"' EXIT

python3 -m venv "${venv_dir}"
"${venv_dir}/bin/pip" install scanoss

# 2. リポジトリをスキャンして結果を JSON へ出力する（暗号指紋のみ送信）
"${venv_dir}/bin/scanoss-py" scan . --output "${out_file}"

# 3. コピーレフトポリシー検査を実行する
"${venv_dir}/bin/scanoss-py" inspect copyleft --input "${out_file}"
```

### 誤検知（False Positive）の管理方針

- 初回運用では除外ファイル（`scanoss.json` 等）を先回りして置かず、実測の検知結果を確認してから最小範囲で対応する。
- 誤検知が確認された場合は、該当ファイルの出所・独自実装である根拠を PR または Issue に記録したうえで、必要最小限の対象のみを `scanoss.json` に登録し、レビューを経て反映する。
- 一時的な回避や無根拠なディレクトリ丸ごと除外を行わない。
