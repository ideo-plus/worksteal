// -*- mode: Bluespec; -*-
// Shell 境界 Quint モデル（shell_delivery_stop.qnt）の 5 境界（10 シナリオ＋ガード否定 5 本）決定論テスト
// すべてのテストは SRS（REQ-WS-018, 019, 020, 029, 033）および Gherkin（SC-012, SC-014, SC-035）に対応し、
// すべてのアクションの到達性とガード否定（.fail()）を検証する。

module shell_delivery_stop_tests {
  import shell_delivery_stop.* from "./shell_delivery_stop"

  // シナリオ 1a（SC-035 / REQ-WS-033）：旧起動の成否不明なら保留を維持する。
  run sc035ShellScenario1UnknownHeldTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(holdUnknownStart)
      .expect(inv and knowledge == KnowUnknown and requests_by_gen.get(2) == 0 and actual_starts_by_gen.get(2) == 0)

  // シナリオ 1a ガード否定：成否不明のまま再割当許可は拒否される。
  run sc035ShellScenario1UnknownReassignFailTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(holdUnknownStart)
      .then(allowReassign.fail())

  // シナリオ 1a ガード否定：成否不明のまま新世代 task-list は拒否される。
  run sc035ShellScenario1UnknownNewGenFailTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(holdUnknownStart)
      .then(beginTaskList(2).fail())

  // シナリオ 1b（SC-035 / REQ-WS-033）：旧担当の生存を確認したら新規起動せず保留を保つ。
  run sc035ShellScenario1OldAliveNoNewStartTest =
    init
      .then(seedUnknownOldLaunch(ExtRunning))
      .then(holdUnknownStart)
      .then(reconcileOldRun)
      .expect(inv and knowledge == KnowAlive and requests_by_gen.get(2) == 0 and actual_starts_by_gen.get(2) == 0)

  // シナリオ 1b ガード否定：旧担当生存確認後の再割当許可は拒否される。
  run sc035ShellScenario1OldAliveReassignFailTest =
    init
      .then(seedUnknownOldLaunch(ExtRunning))
      .then(holdUnknownStart)
      .then(reconcileOldRun)
      .then(allowReassign.fail())

  // シナリオ 1c ガード否定（REQ-WS-033）：確定前再起動の未照合配送から allowReassign は拒否される。
  run sc035ShellScenario1UnreconciledRestartReassignFailTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(true))
      .then(allowReassign.fail())

  // シナリオ 1d ガード否定（Issue #73 案 1）：一覧不在（ExtNotStarted）の自動照合のみでは KnowUnknown のままであり、
  // 運用者の明示確認なしに allowReassign は拒否される。
  run sc035ShellScenario1AutoNotStartedReassignFailTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(reconcileOldRun)
      .then(allowReassign.fail())

  // シナリオ 2a（SC-012, SC-035 / REQ-WS-018, REQ-WS-019, REQ-WS-033）：
  // 自動照合では未確定のまま保留され、運用者の明示確認（operatorConfirmNotStarted）後に新世代で一度起動し確定。
  // 遅れた旧結果は現世代確定を変更しない。
  run sc012And035ShellScenario2ReassignAfterNotStartedTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(reconcileOldRun)
      .then(operatorConfirmNotStarted)
      .then(allowReassign)
      .then(beginTaskList(2))
      .then(requestStart(2))
      .then(resolveExternalStart(2))
      .then(commitDeliveryToDb(2))
      .then(deliverLateOldResult(1))
      .expect(
        inv
          and operator_confirmed_not_started
          and requests_by_gen.get(2) == 1
          and actual_starts_by_gen.get(2) == 1
          and db_committed_gen == Some(2)
          and db_committed_dispatch == Some(2)
          and late_old_rejected_count == 1
      )

  // シナリオ 6（SC-035 / REQ-WS-033 / Issue #73 契約②）：
  // stop_unknown 発生後は worker-stop を再実行せず worker-show で終了を確認し、終了確定後のみ新世代へ進める。
  run sc035ShellScenario6StopUnknownMonitorUntilExitedTest =
    init
      .then(seedUnknownOldLaunch(ExtRunning))
      .then(reconcileOldRun)
      .then(observeStopUnknown)
      .then(monitorStopUnknown(false))
      .then(monitorStopUnknown(true))
      .then(allowReassign)
      .then(beginTaskList(2))
      .then(requestStart(2))
      .then(resolveExternalStart(2))
      .then(commitDeliveryToDb(2))
      .expect(
        inv
          and stop_worker_calls_after_unknown == 0
          and stop_unknown_notified
          and stop_show_checks == 2
          and stop_confirmed_exited
          and requests_by_gen.get(2) == 1
          and actual_starts_by_gen.get(2) == 1
          and db_committed_gen == Some(2)
      )

  // シナリオ 2b（SC-012, SC-035 / REQ-WS-018, REQ-WS-019, REQ-WS-033）：
  // 旧担当の停止確認後に新世代で一度起動し確定。遅れた旧結果は現世代確定を変更しない。
  run sc012And035ShellScenario2ReassignAfterExitedTest =
    init
      .then(seedUnknownOldLaunch(ExtExited))
      .then(reconcileOldRun)
      .then(allowReassign)
      .then(beginTaskList(2))
      .then(requestStart(2))
      .then(resolveExternalStart(2))
      .then(commitDeliveryToDb(2))
      .then(deliverLateOldResult(1))
      .expect(
        inv
          and requests_by_gen.get(2) == 1
          and actual_starts_by_gen.get(2) == 1
          and db_committed_gen == Some(2)
          and db_committed_dispatch == Some(2)
          and late_old_rejected_count == 1
      )

  // シナリオ 2c（SC-035 / REQ-WS-033）：
  // 確定前再起動後に一覧に印が見えない（reconcilePendingCommit(false)）間は未確定保留を維持し、世代 2 再割当を禁止する。
  run sc035ShellScenario2cReassignAfterPreCommitRestartReconcileTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(false))
      .then(reconcilePendingCommit(false))
      .expect(
        inv
          and phase == PhaseHeld
          and knowledge == KnowUnknown
          and gen1_restart_unreconciled
          and requests_by_gen.get(1) == 1
          and requests_by_gen.get(2) == 0
          and actual_starts_by_gen.get(2) == 0
          and db_committed_dispatch == None
      )

  // シナリオ 2c ガード否定（SC-035 / REQ-WS-033）：
  // 確定前再起動後の不可視照合（空一覧）のみでは allowReassign は拒否される。
  run sc035ShellScenario2cInvisibleReconcileReassignFailTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(false))
      .then(reconcilePendingCommit(false))
      .then(allowReassign.fail())

  // シナリオ 3a（SC-014, SC-035 / REQ-WS-020, REQ-WS-033）：
  // DB 確定前の再起動（外部起動済み）→照合で既存 dispatch を特定し再要求 0 で確定、確定後再起動も再要求 0。
  run sc014And035ShellScenario3RestartBeforeCommitAlreadyStartedTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(true))
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .then(restartAfterDbCommit)
      .expect(
        inv
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and redelivery_after_commit_count == 0
          and db_committed_dispatch == Some(1)
          and reopened_db_dispatch == Some(1)
          and reopened_db_key == Some(1)
      )

  // シナリオ 3b（SC-014, SC-035 / REQ-WS-020, REQ-WS-033）：
  // DB 確定前の再起動後に一覧に印が見えない（reconcilePendingCommit(false)）間は、
  // 複数回照合しても同一配送キーで保留を続け、起動再送も再割当も行わない。
  run sc014And035ShellScenario3RestartBeforeCommitNotStartedTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(false))
      .then(reconcilePendingCommit(false))
      .then(reconcilePendingCommit(false))
      .expect(
        inv
          and phase == PhaseHeld
          and knowledge == KnowUnknown
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 0
          and redelivery_before_commit_count == 0
          and redelivery_after_commit_count == 0
          and db_committed_dispatch == None
      )

  // シナリオ 3c（SC-014, SC-035 / REQ-WS-020, REQ-WS-033）：
  // 外部結果判明後・DB 確定前（PhaseStartOutcomeKnown）の再起動では実起動数を再加算せず照合・確定する。
  run sc014And035ShellScenario3RestartAfterOutcomeBeforeDbCommitTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(resolveExternalStart(1))
      .then(restartAfterExternalOutcomeBeforeDbCommit)
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .then(restartAfterDbCommit)
      .expect(
        inv
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and redelivery_after_commit_count == 0
          and db_committed_dispatch == Some(1)
          and reopened_db_key == Some(1)
      )

  // シナリオ 4（SC-035 / REQ-WS-033）：
  // task-list 中に停止要求を受けたら worker-start を開始せず停止し、DB に新規起動確定を残さない。
  run sc035ShellScenario4StopDuringTaskListTest =
    init
      .then(beginTaskList(1))
      .then(requestStop)
      .then(abortBeforeWorkerStart)
      .expect(
        inv
          and phase == PhaseStopped
          and requests_by_gen.get(1) == 0
          and actual_starts_by_gen.get(1) == 0
          and db_committed_dispatch == None
      )

  // シナリオ 4 ガード否定：task-list 中の停止要求後は requestStart が拒否される。
  run sc035ShellScenario4StopBlocksRequestStartFailTest =
    init
      .then(beginTaskList(1))
      .then(requestStop)
      .then(requestStart(1).fail())

  // シナリオ 5a（SC-035 / REQ-WS-033）：
  // worker-start 開始後の停止要求では着手済みの結果を SQLite へ永続化し、再オープンで読める。
  run sc035ShellScenario5StopDuringWorkerStartPersistsTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(requestStop)
      .then(resolveExternalStart(1))
      .then(commitDeliveryToDb(1))
      .then(finishStopAfterCommit)
      .then(reopenDbAfterStop)
      .expect(
        inv
          and phase == PhaseStopped
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and db_committed_dispatch == Some(1)
          and reopened_db_dispatch == Some(1)
          and reopened_db_key == Some(1)
      )

  // シナリオ 5c（SC-035 / REQ-WS-033）：
  // 外部結果判明後・DB 確定前（PhaseStartOutcomeKnown）の停止要求でも着手済みの結果を SQLite へ永続化し、再オープンで読める。
  run sc035ShellScenario5StopAfterExternalOutcomePersistsTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(resolveExternalStart(1))
      .then(requestStop)
      .then(commitDeliveryToDb(1))
      .then(finishStopAfterCommit)
      .then(reopenDbAfterStop)
      .expect(
        inv
          and phase == PhaseStopped
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and db_committed_dispatch == Some(1)
          and reopened_db_dispatch == Some(1)
          and reopened_db_key == Some(1)
      )

  // シナリオ 5b（SC-035 / REQ-WS-033）：
  // worker-start 開始後の停止要求で成否不明のまま停止しても配送識別子を永続保持し、再起動後に同一キーで照合・確定する。
  run sc035ShellScenario5StopPreservingUnconfirmedAndReconcileTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(requestStop)
      .then(finishStopPreservingUnconfirmed)
      .then(restartFromStoppedUnconfirmed(true))
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .expect(
        inv
          and phase == PhaseCommitted
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and db_committed_dispatch == Some(1)
          and db_committed_key == Some(1)
          and persisted_unconfirmed_key == None
      )

  // シナリオ 5d（SC-035 / REQ-WS-033）：
  // 応答喪失後の停止・再起動で一覧に印が見えない間は同一配送キーと起動要求数を保ったまま保留し、
  // 照合前に再停止・再起動しても永続キーを失わず、後の照合で印を確認したら再要求 0 で確定する。
  run sc035ShellScenario5dInvisibleMarkerHoldAndReStopPreservesKeyTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(requestStop)
      .then(finishStopPreservingUnconfirmed)
      .then(restartFromStoppedUnconfirmed(true))
      .then(reconcilePendingCommit(false))
      .then(requestStop)
      .then(finishStopPreservingUnconfirmed)
      .then(restartFromStoppedUnconfirmed(true))
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .expect(
        inv
          and phase == PhaseCommitted
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and db_committed_dispatch == Some(1)
          and db_committed_key == Some(1)
          and persisted_unconfirmed_key == None
      )
  // シナリオ 5e（SC-035 / REQ-WS-033）：
  // 異常終了（restartBeforeDbCommit）後の不可視照合中に停止要求を受けた場合も、
  // 最初の永続保持前であっても同じ配送識別子を永続保持して停止し、再起動後に照合・確定する。
  run sc035ShellScenario5eCrashRestartInvisibleStopPreservesKeyTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(true))
      .then(reconcilePendingCommit(false))
      .then(requestStop)
      .then(finishStopPreservingUnconfirmed)
      .then(restartFromStoppedUnconfirmed(true))
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .expect(
        inv
          and phase == PhaseCommitted
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and db_committed_dispatch == Some(1)
          and db_committed_key == Some(1)
          and persisted_unconfirmed_key == None
      )

  // シナリオ 5f（SC-035 / REQ-WS-033）：
  // 未起動の旧配送（seedUnknownOldLaunch(ExtNotStarted)）を停止しても同一配送キーを永続保持し、
  // 再起動後に外部実起動が確認された場合は同一キー照合で旧 Run 稼働中（KnowAlive）を確認して確定する。
  run sc035ShellScenario5fSeedUnknownNotStartedStopAndReconcileTest =
    init
      .then(seedUnknownOldLaunch(ExtNotStarted))
      .then(requestStop)
      .then(finishStopPreservingUnconfirmed)
      .then(restartFromStoppedUnconfirmed(true))
      .then(reconcilePendingCommit(true))
      .then(commitDeliveryToDb(1))
      .expect(
        inv
          and phase == PhaseCommitted
          and old_run_knowledge == KnowAlive
          and requests_by_gen.get(1) == 1
          and actual_starts_by_gen.get(1) == 1
          and redelivery_before_commit_count == 0
          and db_committed_dispatch == Some(1)
          and db_committed_key == Some(1)
          and persisted_unconfirmed_key == None
      )

  // シナリオ 2d（SC-035 / Issue #73 案 1a）：
  // 同一 Run 内の DB 確定前再起動で未照合（gen1_restart_unreconciled=true）かつ印不可視のまま保留された後、
  // 運用者の明示確認（operatorConfirmNotStarted）で未照合を解消して新世代（gen=2）へ再割当できる。
  run sc035ShellScenario2dSameRunRestartConfirmNotStartedTest =
    init
      .then(beginTaskList(1))
      .then(requestStart(1))
      .then(restartBeforeDbCommit(false))
      .then(reconcilePendingCommit(false))
      .then(operatorConfirmNotStarted)
      .then(allowReassign)
      .then(beginTaskList(2))
      .then(requestStart(2))
      .then(resolveExternalStart(2))
      .then(commitDeliveryToDb(2))
      .expect(
        inv
          and phase == PhaseCommitted
          and operator_confirmed_not_started
          and not(gen1_restart_unreconciled)
          and db_committed_gen == Some(2)
          and db_committed_dispatch == Some(2)
          and db_committed_key == Some(2)
          and committed_gens == Set(2)
      )
}
