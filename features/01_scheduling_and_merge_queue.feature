Feature: スケジューリング・DAG依存解決・マージキュー解放と脱落スティーリング
  worksteal は GitHub を一次真実として同期し、2層キューと優先順位・枠上限・DAG依存関係に従って
  決定論的にワーカーへタスクを割り当て、マージキュー投入時の即時解放と脱落PRの最優先スティーリングを行う。

  Background:
    Given リポジトリ "ideo-plus/worksteal" の RepoPool が max_workers=2 で初期化されている
    And グローバルホスト資源上限はすべて許容範囲内である
    And デーモンおよび対象リポジトリは一時停止されていない

  Rule: 正常系の同期・優先順位・枠上限・DAG依存関係を守る

    @SC-001 @REQ-WS-001 @REQ-WS-008 @REQ-WS-011
    Scenario: GitHub 同期から優先度順割当・PR 作成・完了までの正常系フロー
      Given GitHub に依存なしの通常 Issue #10 と bug-first ラベル付き Issue #11 が登録されている
      And ワーカー "worker-1" と "worker-2" がともに Idle 状態である
      When worksteal が GitHub 同期とスケジューリング評価を実行する
      Then Issue #11 が PriorityTier=BugFirst として Issue #10 より先に "worker-1" へ割り当てられる
      And Issue #10 が PriorityTier=Normal として "worker-2" へ割り当てられる
      And 各割当に対して単調増加する FencingEpoch が発行される
      When "worker-1" が最新 epoch で Issue #11 の PR #101 作成とマージ完了を報告する
      Then Issue #11 のタスク状態が Completed へ遷移し "worker-1" が Idle へ戻る

    @SC-002 @REQ-WS-006
    Scenario: リポジトリ別ワーカー枠上限（max_workers）を厳守する
      Given リポジトリ "ideo-plus/worksteal" に実行可能な Issue #20, #21, #22 が存在する
      And max_workers は 2 である
      When worksteal がスケジューリング評価を実行する
      Then 割当済みアクティブワーカー数は 2 を超えない
      And 1 件のタスクは GlobalPriorityQueue に Queued のまま待機する

    @SC-003 @REQ-WS-008
    Scenario: DAG の blocked by 未解決依存タスクは着手せず、依存解消後に着手する
      Given Issue #30 が未完了であり Issue #31 が Issue #30 に blocked by で依存している
      And 空きワーカー "worker-1" が存在する
      When worksteal が GitHub 同期とスケジューリング評価を実行する
      Then Issue #31 は Blocked 状態となり "worker-1" へ割り当てられない
      When GitHub 上で Issue #30 が CLOSED になり worksteal が同期を実行する
      Then Issue #31 は Queued 状態へ遷移し空きワーカーへ割当可能になる

    @SC-004 @REQ-WS-011
    Scenario: グローバル優先キューの 4 段階優先順位を厳格に守る
      Given GlobalPriorityQueue に以下の 4 タスクがすべて実行可能状態で存在する
        | task_id | 種別                       | priority_tier      |
        | PR#41   | マージキュー脱落リカバリ   | MergeQueueRecovery |
        | PR#42   | 1時間超滞留PR・CI回収      | StalePrRecovery    |
        | Issue#43| bug-first ラベル付きバグ   | BugFirst           |
        | Issue#44| 通常機能タスク             | Normal             |
      And 空きワーカーが 1 台ずつ順番に発生する
      When worksteal が 4 回連続でスケジューリング選択を実行する
      Then 選択順序は PR#41、PR#42、Issue#43、Issue#44 の順となる

  Rule: マージキュー投入で担当ワーカーを即時解放し、脱落 PR を最優先でスティールする

    @SC-005 @REQ-WS-012
    Scenario: PR がマージキューへ投入された時点で担当ワーカーを解放し次タスクへ着手させる
      Given "worker-1" が Issue #50 を担当し PR #150 を作成済みである
      And GlobalPriorityQueue に実行可能な Issue #51 が待機している
      When GitHub から PR #150 が Merge Queue へ投入されたイベントを受信する
      Then Issue #50 のタスク状態が InMergeQueue へ遷移する
      And "worker-1" のリースが解放され Idle 状態へ戻る
      And 次のスケジューリング評価で "worker-1" に Issue #51 が割り当てられる

    @SC-006 @REQ-WS-013 @REQ-WS-021
    Scenario: マージキュー脱落 PR を空きワーカーが最優先でスティールし新規 child worktree でリカバリする
      Given PR #160 が InMergeQueue 状態であり元の担当 "worker-1" は別タスク Issue #61 を実行中である
      And "worker-2" が Idle 状態である
      And GlobalPriorityQueue に通常タスク Issue #62 が待機している
      When PR #160 がマージキューから CI 失敗で脱落したイベントを受信する
      Then PR #160 が PriorityTier=MergeQueueRecovery で GlobalPriorityQueue へ投入される
      And "worker-2" が Issue #62 より優先して PR #160 をスティールする
      And "worker-1" の元 worktree には一切触れず "worker-2" 用に新規 child worktree でリモート PR ブランチがチェックアウトされる

  Rule: ULID サロゲートキーによる 1 タスク対複数 Issue・1 タスク対 1 PR の集約規則と排他性を守る

    @SC-037 @REQ-WS-009 @REQ-WS-034
    Scenario: 複数 Issue を 1 タスクへ束ねて投入し単一の ULID タスクキーと 1 本の PR で処理する
      Given GitHub に依存なしの Issue #201, #202, #203 が登録されている
      When 担当 Orca Bot が worksteal enqueue --repo ideo-plus/worksteal --issues 202,201 --parent-issue 200 を実行する
      And worksteal が通常の GitHub 自動同期で単独 Issue #203 を取り込む
      Then Issue #201, #202 はダミー親 Issue を作らず 1 つの 26 文字 ULID タスクキーと昇順正規化済みの linked_issues [201, 202] および任意参照 parent_issue=200 を持つ単一タスクとして登録される
      And 単独 Issue #203 は別の 26 文字 ULID タスクキーと 1 要素の linked_issues [203] を持つタスクとして登録される
      And 複数 Issue を束ねたタスクに対してワーカーが作成・紐付けする PR は最大 1 本である

    @SC-038 @REQ-WS-008 @REQ-WS-035
    Scenario: 複数 Issue タスクではタスク内包含の blocked by を内部解決とし外部依存全件が CLOSED になるまで Blocked を維持する
      Given Issue #211 と Issue #212 を束ねた 1 タスクが登録されている
      And Issue #212 は同一タスク内の Issue #211 と外部の未完了 Issue #210 の双方に blocked by で依存している
      And 空きワーカー "worker-1" が存在する
      When worksteal が GitHub 同期とスケジューリング評価を実行する
      Then 同一タスク内の Issue #211 への依存は内部解決として除外されるが外部 Issue #210 が未解決のためタスクは Blocked 状態を維持し割り当てられない
      When GitHub 上で外部 Issue #210 が CLOSED になり worksteal が同期を実行する
      Then 未解決の外部 blocked by 依存が 0 件となりタスクは Queued 状態へ遷移して "worker-1" へ割当可能になる

    @SC-039 @REQ-WS-011 @REQ-WS-036
    Scenario: 複数 Issue タスクは linked_issues 内の最高優先度を継承しローカル上書きおよび上位リカバリ Tier と整合する
      Given 通常ラベルの Issue #221 と bug ラベル付きの Issue #222 を束ねた 1 タスク T1 と、通常ラベルの単独 Issue #223 のタスク T2 が実行可能状態で存在する
      When worksteal が優先度集約とスケジューリング選択を実行する
      Then T1 は linked_issues 内の最高優先度 BugFirst を継承し Normal の T2 より先に選択される
      When T1 にローカル優先度上書き Normal が設定される一方で T1 の PR がマージキューから脱落する
      Then ベース優先度よりローカル上書きが優先されるが、マージキュー脱落時はさらに上位の MergeQueueRecovery が優先適用される

    @SC-040 @REQ-WS-034
    Scenario: 既存アクティブタスクに帰属済みの Issue を含む新規タスク投入を Issue 排他性違反として拒否する
      Given Issue #231 と Issue #232 を保持する未完了のアクティブタスクが既に登録されている
      When 担当 Orca Bot が重複する Issue #232 を含む worksteal enqueue --repo ideo-plus/worksteal --issues 232,233 を実行する
      Then Issue 排他性違反として投入が拒否され、既存アクティブタスクおよびプール状態は一切変更されない

    @SC-041 @REQ-WS-034
    Scenario: 既存アクティブタスクに紐づく PR 番号の重複紐付けを PR 一意性違反として拒否する
      Given アクティブタスク T1 に PR #340 が既に紐付いている
      When 別のアクティブタスク T2 に対して同一の PR #340 を紐付ける操作または同期が到着する
      Then PR 一意性違反として紐付けが拒否され、T1 および T2 の状態は一切変更されない

    @SC-042 @REQ-WS-037
    Scenario: PR マージ後のリコンシリエーションで linked_issues 全件が CLOSED であることを確認して完了にする
      Given Issue #251 と Issue #252 を束ねたタスク T1 の PR #350 が InMergeQueue 状態である
      When GitHub 上で PR #350 がマージされ、リコンシリエーションで Issue #251 と Issue #252 の双方が CLOSED であることを確認する
      Then タスク T1 の状態が Completed へ遷移する
      And 担当 Orca Bot への閉じ漏れ警告通知は発行されない

    @SC-043 @REQ-WS-026 @REQ-WS-037
    Scenario: PR マージ後に linked_issues の一部が未クローズのまま残る場合は閉じ漏れとして担当 Orca Bot へ警告通知する
      Given Issue #261 と Issue #262 を束ねたタスク T1 の PR #360 が InMergeQueue 状態であり、issue_close_verify_grace_sec は 120 秒である
      When GitHub 上で PR #360 がマージされたが、120 秒経過後のリコンシリエーションでも Issue #261 は CLOSED で Issue #262 が未クローズのままである
      Then タスク T1 は Completed へ遷移せず AwaitingIssueClose 状態を維持する
      And 担当 Orca Bot へ未クローズの Issue #262 を明示した閉じ漏れ警告通知が 1 回発行され、閉じ漏れが黙殺されない
      When その後 GitHub 上で Issue #262 が CLOSED になりリコンシリエーションが実行される
      Then タスク T1 の状態が Completed へ遷移する
