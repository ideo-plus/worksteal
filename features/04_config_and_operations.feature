Feature: YAML 設定検証・運用安全網・マルチリポジトリ・二段観測と可観測性
  worksteal は厳格な YAML スキーマ検証、dry-run、pause/resume、複数リポジトリ分離、
  グローバルホスト資源上限、ハイブリッド投入、Webhook＋ポーリング冪等収束、メトリクス、および再起動復元を提供する。

  Rule: worksteal.yaml の起動時 Fail-First 検証と再読込の原子的維持を行う

    @SC-022 @REQ-WS-031
    Scenario: 正常な worksteal.yaml でデーモンが起動に成功する
      Given スキーマバージョン 1 に準拠し全必須項目と許可モデルが妥当な worksteal.yaml が用意されている
      When worksteal デーモンを起動する
      Then スキーマ検証および不変条件検証に合格しデーモンが正常起動する

    @SC-023 @REQ-WS-031
    Scenario Outline: 不正な worksteal.yaml では起動時に Fail-First で非ゼロ終了する
      Given "<invalid_case>" を含む不正な worksteal.yaml が用意されている
      When worksteal デーモンを起動する
      Then デーモンはワーカー起動や外部接続を一切行わず非ゼロ終了コードで即座に終了する
      And 違反フィールドパスと理由が標準エラーへ出力される

      Examples:
        | invalid_case                                            |
        | 必須キー schema_version の欠落                          |
        | repositories[0].max_workers に文字列を指定した型不正    |
        | repositories[0].max_workers に 0 を指定した範囲外値     |
        | global_limits.max_kern_num_files_ratio に 1.2 を指定    |
        | 同一 owner/repo の重複リポジトリ定義                    |
        | スキーマに存在しない未知キーの混入                      |

    @SC-024 @REQ-WS-031
    Scenario Outline: forbidden_models パターンと交差するモデルを含む worksteal.yaml は起動時に拒否される
      Given repositories[0].forbidden_models に ["*high*", "*xhigh*"] が設定されている
      And repositories[0].allowed_models に "<forbidden_model>" が含まれる worksteal.yaml が用意されている
      When worksteal デーモンを起動する
      Then forbidden_models 規則違反によりデーモンは非ゼロ終了コードで即座に終了する

      Examples:
        | forbidden_model          |
        | gemini-4-neon-high       |
        | gemini-4-neon-xhigh      |
        | claude-opus-4-6-xhigh    |

    @SC-025 @REQ-WS-032
    Scenario: 設定再読込失敗時は現行の有効設定を原子的に維持する
      Given 有効な worksteal.yaml（max_workers=2）でデーモンが稼働中である
      When 不正なスキーマを含む worksteal.yaml に対して worksteal reload を実行する
      Then 新設定は一切適用されず現行設定（max_workers=2）が維持される
      And 再読込失敗アラートが記録され設定再読込失敗メトリクスが 1 加算される

    @SC-036 @REQ-WS-006 @REQ-WS-032
    Scenario: 現行 Busy ワーカー数を下回る max_workers 縮小 reload は拒否され現行設定が維持される
      Given リポジトリ "j5ik2o/fraktor-rs" が max_workers=3 で稼働し、現在 3 台のワーカーが Busy である
      When max_workers を 2 へ縮小した worksteal.yaml に対して worksteal reload を実行する
      Then 現行 Busy ワーカー数を下回る枠縮小違反として reload が拒否される
      And 新設定は一切適用されず現行設定（max_workers=3）が維持される
      And 設定再読込失敗メトリクスが 1 加算される

  Rule: dry-run・pause/resume・マルチリポジトリ分離・グローバル資源上限を守る

    @SC-026 @REQ-WS-002
    Scenario: --dry-run モードは判定結果のみを出力し副作用を一切実行しない
      Given 実行可能な Issue #100 と空きワーカー "worker-1" が存在する
      When worksteal を --dry-run オプション付きで実行する
      Then ワーカー割当などの予定された操作一覧が構造化出力される
      And Orca ワーカー起動・Git 作業ツリー変更・GitHub 更新・SQLite 書き込みは一切発生しない

    @SC-047 @REQ-WS-002
    Scenario: DB の無い新規導入でも --dry-run は空の状態から評価し DB を作らない
      Given 状態 DB のファイルが存在しない
      When worksteal を --dry-run オプション付きで実行する
      Then デーモンは空の初期状態から起動し、status は全状態 0 件を返す
      And 状態 DB のファイルは作られない

    @SC-048 @REQ-WS-038
    Scenario: 観測モードは GitHub を読んで取り込み、割当は予定として出すだけで書き込みを一切行わない
      Given 状態 DB のファイルが存在しない
      And 持ち主の無い開いた Issue #120 と、空きワーカー "worker-1" を持つリポジトリが存在する
      When worksteal を観測モードで実行する
      Then Issue #120 は新しいタスクとして取り込まれ、status に Queued として現れる
      And "worker-1" への割当が予定された操作として構造化出力される
      And タスクは新しく Assigned にならず、新しいリースも epoch の発行も状態に残らない
      And /metrics と status が応答する
      And Orca ワーカーの起動・停止・通知、Git 作業ツリーの変更、GitHub の更新、状態 DB の内容の変更は一切発生しない

    @SC-027 @REQ-WS-003
    Scenario: 即時 pause で自動割当を停止し resume で整合状態のまま再開する
      Given 実行可能な Issue #101 と空きワーカー "worker-1" が存在する
      When 運用者が worksteal pause を実行する
      Then 新規タスク割当・スティーリング・自動再開が即座に停止する
      When 運用者が worksteal resume を実行する
      Then 停止前のキュー状態を保持したまま "worker-1" への Issue #101 割当が再開される

    @SC-028 @REQ-WS-005 @REQ-WS-006
    Scenario: 複数リポジトリのワーカープール・スティーリング範囲・許可モデルを完全分離する
      Given 1 デーモンが "ideo-plus/worksteal"（max_workers=2）と "j5ik2o/fraktor-rs"（max_workers=3）を同時管理している
      And "ideo-plus/worksteal" のワーカー 2 台がすべて Busy で追加タスク Issue #110 が待機している
      And "j5ik2o/fraktor-rs" には Idle ワーカーが 2 台存在する
      When worksteal がスケジューリングおよびスティーリング評価を実行する
      Then "j5ik2o/fraktor-rs" の Idle ワーカーは "ideo-plus/worksteal" の Issue #110 をスティールしない
      And 各リポジトリは自身の max_workers と許可モデル制約を独立して適用する

    @SC-029 @REQ-WS-007
    Scenario Outline: グローバルホスト資源上限到達時は全リポジトリ横断で新規割当を抑止する
      Given リポジトリ "ideo-plus/worksteal" と "j5ik2o/fraktor-rs" の双方に実行可能タスクと Idle ワーカーが存在する
      When ホスト資源監視が "<resource_pressure>" を報告する
      Then 全リポジトリ横断で新規タスク割当および新規ワーカー起動が抑止される
      And 資源使用率が上限未満へ回復した後に割当が再開される

      Examples:
        | resource_pressure                                              |
        | kern.num_files 使用率が 0.50 上限に到達（500 permille 以上）   |
        | 同時 Lean ビルド数が max_concurrent_lean_builds 上限に到達     |
        | 同時 Apalache 実行数が max_concurrent_apalache_runs 上限に到達 |

  Rule: ハイブリッド投入・二段観測冪等収束・検証ゲート・可観測性・再起動復元を満たす

    @SC-030 @REQ-WS-009
    Scenario: ハイブリッド投入・一時除外・優先度上書きを GitHub 同期と整合させて反映する
      Given GitHub 同期済みの通常タスク Issue #120 と Issue #121 が存在する
      When 担当 Orca Bot が worksteal enqueue で Issue 紐付けなしのローカルタスクを投入し、Issue #120 を exclude、Issue #121 を BugFirst へ reprioritize する
      Then Issue #120 は元状態を保持したまま一時除外フラグが有効になり割り当てられない
      And Issue #121 は上書き優先度 BugFirst で処理される
      And 新規の 26 文字 ULID タスクキーを持つローカルタスクがキューへ統合され、直後の GitHub 定期ポーリングでもローカル上書きが消失しない

    @SC-031 @REQ-WS-010
    Scenario: Webhook の遅延・重複・順序逆転に対して冪等に同一最新状態へ収束する
      Given PR #130 の状態遷移イベント E1（Open）と E2（InMergeQueue）が発生した
      When ローカル Webhook 受信口へ E2、E2（重複）、E1（遅延・順序逆転）の順で到着する
      Then 同一の冪等遷移関数が重複および古い世代の E1 を無害に吸収し、PR #130 は InMergeQueue のまま整合を保つ

    @SC-032 @REQ-WS-010 @REQ-WS-029
    Scenario: Webhook 欠損時に定期 GraphQL ポーリングでリコンシリエーション収束する
      Given PR #131 が GitHub 上で Merge Queue から脱落したがローカル Webhook イベントが欠損した
      When 定期 GraphQL ポーリングが PR #131 の最新状態を取得し同一冪等遷移関数へ入力する
      Then PR #131 は MergeQueueRecovery として GlobalPriorityQueue へ投入され欠損が自動修復される

    @SC-033 @REQ-WS-027 @REQ-WS-028 @REQ-WS-029
    Scenario: 形式検証・MBT・PBT・AST リンタの必須ゲートがすべて満たされる
      Given 中核ドメインが純粋 Rust 制約を満たし clean-room Quint 仕様が作成されている
      When CI 検証ゲート（Lean 4、Apalache/TLC、空虚仕様防止 4 条件、ITF 1:1 MBT、PBT、worksteal-lint）を実行する
      Then Lean 4 は 7 定理を sorry 0・標準 3 公理・ドリフト 0・警告 0 で通過する
      And Quint はミュータント違反検出と全 action 到達を含む 4 条件を通過する
      And 実行・外部境界層は MBT・PBT・AST リンタをすべて通過する

    @SC-034 @REQ-WS-030
    Scenario: Prometheus /metrics が設定された bind_addr 上で秘密情報を露出せずメトリクスを出力する
      Given metrics.enabled が true、metrics.bind_addr が有効な IP アドレス（既定 "127.0.0.1" または LAN 内明示アドレス）でデーモンが稼働中である
      When GET /metrics を取得する
      Then プール別稼働ワーカー数・キュー長・スティーリング回数・旧 epoch 拒否回数・Escalated 件数・再読込失敗回数が Prometheus 形式で返る
      And 応答およびログに GitHub トークンや Webhook シークレットの値は一切含まれない

    @SC-035 @REQ-WS-033
    Scenario: デーモン再起動後に SQLite WAL から ULID タスク状態と単調増加 epoch が巻き戻らず復元される
      Given デーモンが Issue #140（26 文字 ULID タスクキー）を epoch=12 で割当中に異常終了し launchd により再起動された
      When デーモンが SQLite WAL ストアから状態を復元し次のタスク登録および割当を実行する
      Then 復元後の next_epoch は 13 以上であり過去の epoch=12 以下が再発行されず、永続化済みの ULID タスクおよび Issue 紐付け状態が整合復元される
      And 旧 epoch=12 以前からの遅延完了報告は再起動後も拒否される
      When 配送開始の履歴が残ったまま Orca の Run が変わり、旧 Run の起動結果を確認できない
      Then 回復操作は保留を返し、新しい Run での起動は 0 回である
      When 運用者が旧ワーカーの不在または終了と作業ツリーの状態を確認して回復し、タスクを割当可能に戻す
      Then 安全に割当可能なタスクを次の世代で 1 回だけ起動し、再起動後も dispatch と作業ツリーを読み戻せる
      And 起動前の一覧取得中に停止を受けた場合は新しいワーカーを起動しない
      And 起動中に停止を受けた場合は起動結果とゲート記録の結果を確定してから停止する
      And 最終試行の一覧取得中に停止した場合は試行回数を消費せず、再起動後に同じ印を照合する
      And 停止と同時に最後の worker-list で既存の担当を特定しゲート記録に失敗しても、未使用の試行予約を一度だけ戻し、再起動後は保存した担当の記録だけを再試行する
      And 試行上限前に起動応答を失い、再起動後の複数回の一覧に印が出ない間も、同じ配送キーで照合を続け、先行と後続の起動を送らない
      And 最終試行で起動応答を失った場合は新規起動を保留し、再起動後に照合した dispatch とゲート記録を確定する
      And 先行起動の応答を失うと、同時に期限を迎えた別の起動は停止要求がなくても試行回数を保ち、先行起動の照合とゲート記録が済んでから 1 回だけ実行される
      And 正常応答から得た dispatch を保存済みでゲート記録だけが残ったときは、再起動後も同じタスクとゲート対象の後続起動を保留し、無関係な非ゲート配送を 1 回だけ実行する
      And dispatch の取得元を確認できないときは、ゲート記録が完了するまで全プールの新規起動を保留する
      And 旧担当の終了確認後に Run が再度変わっても、ゲート記録だけを完了する
      And 保存済みまたは推定した作業ツリーの枝か登録位置が一致しない間は回復を保留する
      When 未完了の配送が 0 件のまま Orca の Run が記録と異なる
      Then デーモンは終了コード 3 で止まり、旧 Run の停止の照合が中断することと未処理の停止の件数を作業ツリーのパスなしで示し、記録した Run を書き換えない
      And doctor は起動時と同じ判定を示す
      When 送信開始後または旧 Run 照合で Orca の一覧に配送の冪等印が見つからず不在を確定できない
      Then 自動再起動は 0 回で試行回数は変わらず、既知の担当への停止と通知は配送される
      And 同じ印の重複・一覧の形の異常・Run の相違・不在未確定は原因を区別し、保留ごと・原因ごとに一度だけ担当の Orca Bot へ対象と再確認の手順を知らせる
      When 運用者が外部確認後に対象キーを 1 件ずつ明示指定して未起動確認を実行する
      Then 一括指定は拒否され、dry-run は副作用 0 であり、本番実行は監査記録を残して冪等に未起動確認済みへ進む
      When 旧 Run の担当が不明な停止が残ったまま、運用者が Run を受け入れようとする
      Then 旧 Run の一覧で停止の対象を特定できない間は受け入れを保留し、1 件でも未特定なら全件を受け入れ前の状態に戻す
      When 停止要求の結果が終了未証明のまま不明になる
      Then 停止命令を自動再送せず、放棄操作への自動代替も行わず、状態照会による終了確認と担当の Orca Bot への一度だけの通知へ切り替え、終了確認後に完了する
      When 運用者が Run を明示的に受け入れ、旧 Run から引き継いだ未処理の停止が残っている
      Then 停止が完了するまでどのリポジトリの新規起動も配送しない

  Rule: 配送を決めてから結果を記録するまでに届いた変更を順序どおり扱う

    @SC-044 @REQ-WS-033
    Scenario Outline: 未起動の担当は送信開始までに受理した変更に従う
      Given 未起動と確定している割当が準備を終えた
      When 送信開始に先立ち "<change>" を受理する
      Then 起動の送信もその試行の消費も 0 回である

      Examples:
        | change |
        | 対象リポジトリの設定削除 |
        | agent の許可取消 |
        | モデルの許可取消 |
        | 操作権限の取消 |
        | プールの pause |
        | ホストの資源上限到達 |
        | リースの失効 |
        | ゲートの拒否 |

    @SC-045 @REQ-WS-020
    Scenario: 元の担当に固定した停止失敗通知を再起動後も同じ宛先に再送する
      Given 別々の担当を持つ二つのリポジトリで一方の旧担当への停止命令が確定した
      When そのリポジトリを削除し、同名で新担当を登録した後に停止が失敗する
      And 失敗通知が一度届かずデーモンが再起動する
      Then 失敗通知は元の担当に 1 通届き、別リポジトリの担当と新担当への送信は 0 回である
      And 元の宛先を欠く命令は明示された運用先へ通知し、その指定も欠く場合は未解決のまま再起動後も残る

    @SC-046 @REQ-WS-010
    Scenario: 再取得中に受理した新しい依頼を先の応答で完了しない
      Given 同じ対象への通知 E2 を受理し、GitHub から取り直している
      When 通知 E3 を受理してから E2 の応答が届き、デーモンが再起動する
      Then E3 の対象を再取得し、必要な鮮度の観測を適用する
      And 古い E2 の応答を棄却した場合は対象と鮮度を満たす観測が確認できるまで E2 の義務も残る
      And 完了を記録した後の再起動と同じ通知の再送では完了済みの義務は復活しない
      And PR 未紐付けの担当中タスクでは、所属 Issue の一部・最後・全件が閉じても担当とリース、epoch、リンクを保持する
      And 再オープンを反映した後に古い閉鎖応答が届いても、保存済みの開閉状態は戻らない
      And 別タスクの対象が欠落しても反映可能な Issue の証拠は残り、先行する単独義務は独立に照合できる
