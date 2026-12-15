Feature: 複合ハートビート・即時異常検知・スプリットブレイン防止（フェンシング）
  worksteal はワーカー自己送信に依存せず複合ハートビートで生存を判定し、
  クォータ上限やプロセス異常終了を即時検知するとともに、単調増加 epoch と中断通知の二段守りでスプリットブレインを防ぐ。

  Background:
    Given リポジトリ "ideo-plus/worksteal" の heartbeat.inactivity_timeout_sec は 900 秒、heartbeat.grace_period_sec は 120 秒である
    And "worker-1" が Issue #70 を epoch=5 で実行中である
    And "worker-2" が Idle 状態である

  Rule: 複合ハートビートで活動中のワーカーを守り、明確な異常は即座に停止判定する

    @SC-007 @REQ-WS-016
    Scenario Outline: クォータ上限またはプロセス異常終了をタイムアウト待ちせず即時停止判定する
      Given "worker-1" の最終活動からの経過時間が 30 秒である
      When worksteal が "worker-1" の状態として "<fault_signal>" を観測する
      Then 無活動タイムアウト 900 秒の経過を待たず即座に "worker-1" が Faulted と判定される
      And Issue #70 がスティーリング可能状態へ移行する

      Examples:
        | fault_signal            |
        | HTTP 429 クォータ上限   |
        | Orca 状態 QuotaPaused   |
        | Orca 状態 Errored       |

    @SC-008 @REQ-WS-015
    Scenario: 作業ツリー内プロセス実行中は複合ハートビートによりリースが延長される
      Given "worker-1" の Orca 状態が Working である
      And 最終チャット活動時刻から 1000 秒経過しているが作業ツリー内で cargo test プロセスが実行中である
      When worksteal が複合ハートビート評価を実行する
      Then "worker-1" のリースが自動延長される
      And "worker-1" は Faulted にならず Issue #70 はスティールされない

    # 2026-12-15 の heavy-queue の引退に合わせ、延長の信号を作業ツリー内プロセスの観測だけにした（Q6 の改訂）。
    # SC-009 は heavy-queue 実行中の延長から、この否定のシナリオに付け替えた。
    @SC-009 @REQ-WS-015
    Scenario: Orca 状態が Working でも作業ツリー内プロセスが観測されなければリースは延長されない
      Given "worker-1" の Orca 状態が Working である
      And 最終活動時刻から 1000 秒経過しており、作業ツリー内プロセスは観測されない
      When worksteal が複合ハートビート評価を実行する
      Then "worker-1" のリースは延長されず、最終活動時刻は前進しない
      And 経過時間が 900 秒＋猶予 120 秒以内なので "worker-1" はまだ Faulted にならず Issue #70 はスティールされない

    @SC-010 @REQ-WS-017
    Scenario: 作業ツリー内プロセスなしの無活動でも 15 分＋猶予 2 分以内であればリースを維持する
      Given "worker-1" の作業ツリー内プロセスが存在しない
      And 最終活動時刻からの経過時間が 1020 秒（900 秒＋猶予 120 秒以内）である
      When worksteal が複合ハートビート評価を実行する
      Then "worker-1" のリースはまだ失効しない
      And Issue #70 はスティールされない

    @SC-011 @REQ-WS-014 @REQ-WS-017
    Scenario: 作業ツリー内プロセスなしの無活動が 15 分＋猶予 2 分を超過するとリース失効しローカル deque 残タスクを含めスティールされる
      Given "worker-1" の LocalDeque に派生子タスク Issue #71 が積まれている
      And "worker-1" の作業ツリー内プロセスが存在しない
      And 最終活動時刻からの経過時間が 1021 秒（900 秒＋猶予 120 秒超過）である
      When worksteal が複合ハートビート評価とスティーリング選択を実行する
      Then "worker-1" のリースが失効し Faulted 状態となる
      And Issue #70 および LocalDeque 残タスク Issue #71 が再割当対象となる
      And 空きワーカー "worker-2" が Issue #70 をスティールし、同一タスクの二重割当は 0 件である

  Rule: 単調増加 epoch と旧ワーカー中断通知の二段守りでスプリットブレインを防ぐ

    @SC-012 @REQ-WS-018 @REQ-WS-019
    Scenario: スティーリング後に新 epoch が発行され旧 epoch からの完了報告と状態更新を拒否する
      Given "worker-1" が Faulted となり "worker-2" が Issue #70 を新 epoch=6 でスティールした
      When 旧担当 "worker-1" から旧 epoch=5 の完了報告および状態更新要求が到着する
      Then worksteal は旧 epoch=5 の要求を StaleEpoch エラーで無条件に拒否する
      And Issue #70 の担当は "worker-2"（epoch=6）のまま変更されない
      And 旧 epoch 拒否メトリクスが 1 加算される

    @SC-013 @REQ-WS-019
    Scenario: 旧 epoch を持つワーカーからの push 入口要求を拒否する
      Given Issue #70 の最新 epoch が 6（担当 "worker-2"）である
      When "worker-1" が旧 epoch=5 を提示して push 入口の許可検証を要求する
      Then worksteal は push 入口を拒否し外部リモートリポジトリへの反映を阻止する

    @SC-014 @REQ-WS-020
    Scenario: スティーリング確定時に旧ワーカーへ中断通知を送信する
      Given "worker-1" が Issue #70（epoch=5）のリースを失効した
      When "worker-2" への Issue #70（epoch=6）のスティーリングが確定する
      Then 旧担当 "worker-1" に対して旧 epoch=5 の無効化と新 epoch=6 への移譲を示す中断通知または停止指示が送信される
      And 担当 Orca Bot への引き継ぎ通知は、同じリポジトリ・タスク・新 epoch の起動成功を永続化するまで保留される
      And 未起動のまま配送を断念または取り消した場合、再起動後も引き継ぎ通知は 0 回である
      And 起動成功後に通常どおり配送を完了した場合、引き継ぎ通知は 1 回である
      And 通知送信後、配送完了を永続化する前にクラッシュした場合、再起動後に同じ冪等キーで再配送される
