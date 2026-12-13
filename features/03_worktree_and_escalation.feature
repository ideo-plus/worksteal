Feature: 作業ツリー引き継ぎ 3 分岐・ポイズンピル対策・権限境界
  worksteal はスティーリング時の作業ツリー引き継ぎで未 push 差分を一切消失させず、
  連続失敗上限到達や禁止操作要求時は自動実行を止めて担当 Orca Bot へ原因サマリ付きで Escalated 通知する。

  Background:
    Given リポジトリ "ideo-plus/worksteal" の retry.max_attempts は 3、retry.backoff_secs は [30, 120, 300] である
    And 担当 Orca Bot は "worksteal-lieutenant" である

  Rule: スティーリング時の作業ツリー引き継ぎ 3 分岐で未 push 差分を保全する

    @SC-015 @REQ-WS-021
    Scenario: PR 既存時は元 worktree に触れず新規 child worktree でリモート PR ブランチをチェックアウトする
      Given Issue #80 に紐づくリモート PR #180（ブランチ "fix/issue-80"）が既に存在する
      And 旧担当 "worker-1" が元 worktree "/worktrees/ws-80-old" で Faulted となった
      When 空きワーカー "worker-2" が Issue #80 をスティールする
      Then 元 worktree "/worktrees/ws-80-old" への変更・削除は一切行われない
      And "worker-2" 用に新規 child worktree が作成されリモートブランチ "fix/issue-80" がチェックアウトされる

    @SC-016 @REQ-WS-022
    Scenario: PR 未作成でもリモート作業ブランチへ push 済みであれば新規 worktree で続行する
      Given Issue #81 は PR 未作成だがリモートブランチ "feat/issue-81" へ最新コミットが push 済みである
      And 旧 worktree に未 push コミットおよび未コミット差分は存在しない
      When 空きワーカー "worker-2" が Issue #81 をスティールする
      Then "worker-2" 用に新規 child worktree が作成されリモートブランチ "feat/issue-81" から作業を続行する

    @SC-017 @REQ-WS-023
    Scenario: PR 未作成かつ未 push ローカル差分残存時は handover_or_escalate ポリシーで安全条件を満たす既存 worktree を引き継ぐ
      Given リポジトリの worktree.unpushed_diff_policy が "handover_or_escalate" である
      And Issue #82 は PR 未作成であり旧 worktree "/worktrees/ws-82" に未 push コミット・未コミット変更・untracked ファイルが残存している
      And 旧ワーカーおよび作業ツリー内プロセスの終了確認済み・".git/index.lock" 不在・rebase/merge/cherry-pick/bisect 非進行中・detached HEAD 非該当のすべてを満たしている
      When 空きワーカー "worker-2" が Issue #82 をスティールする
      Then 未 push 差分を保持したまま既存 worktree "/worktrees/ws-82" が "worker-2" へ引き継がれる
      And ローカル差分の破棄や黙殺は一切行われない

    @SC-018 @REQ-WS-023
    Scenario: 未 push ローカル差分が残存し既存 worktree を安全に引き継げない場合は差分を保全して Escalated にする
      Given Issue #83 は PR 未作成であり旧 worktree "/worktrees/ws-83" に未 push ローカル差分（untracked・detached HEAD・git stash・diverged を含む）が残存している
      And リポジトリの worktree.unpushed_diff_policy が "escalate_only" である、または安全引き継ぎ条件のいずれかが未充足もしくは検査不能である
      When worksteal が Issue #83 のスティーリング可否を判定する
      Then Issue #83 は差分を保持したまま Escalated 状態へ遷移する
      And 担当 Orca Bot "worksteal-lieutenant" へ未保存差分ありの原因サマリと worktree パスが通知される
      And worktree パスは通知の生成時に確定した宛先と経路の通知本文にだけ含まれ、宛先または経路が変わった間は送られない
      And 未 push 差分は一切削除・上書きされない

  Rule: ポイズンピル 3 回上限とバックオフ、および禁止操作 5 領域の無条件 Escalated を守る

    @SC-019 @REQ-WS-024 @REQ-WS-026
    Scenario: 連続失敗・スティールがバックオフを経て 3 回上限に到達したとき Escalated と担当 Orca Bot 通知を行う
      Given Issue #90 の RetryTracker が attempts=0、limit=3、backoff_secs=[30, 120, 300] である
      When Issue #90 が 1 回目の失敗またはスティールを起こす
      Then attempts=1 となり 30 秒間の Cooldown 状態へ遷移する
      When バックオフ経過後に再実行され 2 回目の失敗またはスティールを起こす
      Then attempts=2 となり 120 秒間の Cooldown 状態へ遷移する
      When バックオフ経過後に再実行され 3 回目の失敗またはスティールを起こす
      Then attempts=3 に到達し Issue #90 は自動再試行を停止して Escalated 状態へ遷移する
      And 担当 Orca Bot "worksteal-lieutenant" へタスク ID・失敗履歴・最終 epoch・原因サマリ付き通知が送信される

    @SC-020 @REQ-WS-004 @REQ-WS-025
    Scenario Outline: 禁止操作 5 領域（履歴破壊を伴うブランチ削除を含む）を要求された場合は自動実行せず無条件に Escalated へ遷移する
      Given Issue #95 が実行中またはリカバリ判定中である
      When 次の手順として禁止操作 "<restricted_action>" が必要と判定される
      Then worksteal は "<restricted_action>" を一切実行しない
      And Issue #95 が無条件に Escalated 状態へ遷移する
      And 担当 Orca Bot "worksteal-lieutenant" へ禁止操作の種別と理由を含む通知が送信される

      Examples:
        | restricted_action                                |
        | ForcePush（履歴破壊を伴うブランチ削除を含む）    |
        | BranchProtectionChange                           |
        | DesignApproval                                   |
        | CiWorkflowChangeApproval                         |
        | ExternalRepoOperation                            |

    @SC-021 @REQ-WS-004 @REQ-WS-025 @REQ-WS-026
    Scenario: 許可範囲内の通常操作は自動実行し、判断・例外対応のみを担当 Orca Bot へ委譲する
      Given Issue #96 のリカバリ手順が通常ブランチ作業・通常 PR 更新・通常マージキュー再投入のみで構成される
      When worksteal が権限境界判定を実行する
      Then 禁止操作には該当せず自動実行が許可される
      And 担当 Orca Bot への不要なエスカレーションは発生しない
