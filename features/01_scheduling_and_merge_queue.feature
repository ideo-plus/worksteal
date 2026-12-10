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
