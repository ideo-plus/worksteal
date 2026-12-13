// -*- mode: Bluespec; -*-
// worksteal Imperative Shell 境界（配送回復・停止）独立 Quint 仕様
//
// 本仕様は docs/spec/srs.md（REQ-WS-018, REQ-WS-019, REQ-WS-020, REQ-WS-029, REQ-WS-033）および
// features/（SC-012, SC-014, SC-035）から導出した、既存の割当モデル（worksteal.qnt）とは独立の
// Shell 境界モデルである。外部起動要求・外部結果判明・SQLite 確定を別々の遷移に分離する。
//
// Veil 連携規則：予約語 `invariant` は識別子名に一切使用せず、`inv` および `*Inv` を使用する。

module shell_delivery_stop {
  // ===========================================================================
  // 1. 基本型・直和型（文字列リテラルを使わず厳格 ITF 値互換を保つ）
  // ===========================================================================
  type Gen = int
  type DispatchId = int
  type DeliveryKey = int

  type OptInt = None | Some(int)

  // 外部（Orca）側の真実（照合するまで Shell からは不可視）
  type ExternalFact =
    | ExtNotStarted
    | ExtRunning
    | ExtExited

  // Shell が照合を通じて獲得した旧起動・進行中起動の知識
  type Knowledge =
    | KnowUnknown
    | KnowNotStarted
    | KnowAlive
    | KnowExited
    | KnowStarted

  // Shell 境界の配送・停止フェーズ
  type DeliveryPhase =
    | PhaseIdle
    | PhaseTaskListing
    | PhaseWorkerStarting
    | PhaseStartOutcomeKnown
    | PhaseCommitted
    | PhaseHeld
    | PhaseStopped

  pure val GENS: Set[Gen] = Set(1, 2)

  // ===========================================================================
  // 2. 状態変数
  // ===========================================================================
  var phase: DeliveryPhase
  var current_gen: Gen
  var pending_delivery_key: DeliveryKey
  var external_fact: ExternalFact
  var knowledge: Knowledge
  // 旧 Run（gen=1）の照合知識（gen=2 の確定前再起動と分離して保持する）
  var old_run_knowledge: Knowledge
  // 世代 1 の確定前再起動が未照合のまま残っているか（reconcilePendingCommit まで gen=2 再割当を禁止）
  var gen1_restart_unreconciled: bool
  var reassign_allowed: bool
  var stop_requested: bool
  var stop_during_task_list: bool
  var stop_during_worker_start: bool
  // 停止要求を受信した時点の現世代要求数・実起動数のスナップショット
  var requests_at_stop: int
  var actual_starts_at_stop: int
  var external_dispatch: OptInt
  var db_committed_gen: OptInt
  var db_committed_dispatch: OptInt
  var db_committed_key: OptInt
  // worker-start 開始後の停止で成否不明のまま次回照合用に永続保持した配送識別子（REQ-WS-033）
  var persisted_unconfirmed_key: OptInt
  var reopened_db_gen: OptInt
  var reopened_db_dispatch: OptInt
  var reopened_db_key: OptInt
  var committed_gens: Set[Gen]
  var requests_by_gen: Gen -> int
  var actual_starts_by_gen: Gen -> int
  var late_old_rejected_count: int
  var restarts_before_commit: int
  var restarts_after_commit: int
  var redelivery_before_commit_count: int
  // 直前の DB 確定前再起動時点における redelivery_before_commit_count のスナップショット
  var redelivery_count_at_last_restart: int
  // 直前の DB 確定前再起動で外部がすでに実起動済みだったか
  var last_restart_found_running: bool
  var redelivery_after_commit_count: int
  // 運用者が外部確認のうえ明示コマンド（confirm-not-started）で未起動を確定したか（Issue #73 案 1a）
  var old_run_seeded: bool
  var operator_confirmed_not_started: bool
  // stop_unknown 発生後の worker-show 監視状態（Issue #73 契約②）
  var stop_unknown_active: bool
  var stop_worker_calls_after_unknown: int
  var stop_unknown_notified: bool
  var stop_show_checks: int
  var stop_confirmed_exited: bool

  // ===========================================================================
  // 3. 初期状態
  // ===========================================================================
  action init: bool = all {
    phase' = PhaseIdle,
    current_gen' = 1,
    pending_delivery_key' = 1,
    external_fact' = ExtNotStarted,
    knowledge' = KnowNotStarted,
    old_run_knowledge' = KnowNotStarted,
    gen1_restart_unreconciled' = false,
    reassign_allowed' = false,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = None,
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = None,
    reopened_db_dispatch' = None,
    reopened_db_key' = None,
    committed_gens' = Set(),
    requests_by_gen' = Map(1 -> 0, 2 -> 0),
    actual_starts_by_gen' = Map(1 -> 0, 2 -> 0),
    late_old_rejected_count' = 0,
    restarts_before_commit' = 0,
    restarts_after_commit' = 0,
    redelivery_before_commit_count' = 0,
    redelivery_count_at_last_restart' = 0,
    last_restart_found_running' = false,
    redelivery_after_commit_count' = 0,
    old_run_seeded' = false,
    operator_confirmed_not_started' = false,
    stop_unknown_active' = false,
    stop_worker_calls_after_unknown' = 0,
    stop_unknown_notified' = false,
    stop_show_checks' = 0,
    stop_confirmed_exited' = false,
  }

  // ===========================================================================
  // 4. 遷移（外部起動要求・外部結果判明・SQLite 確定・照合・再起動・停止を分離）
  // ===========================================================================

  // シナリオ 1/2 の前提：旧世代（gen=1）の起動要求を送ったが成否不明のまま Run 切替または応答喪失した状態。
  // external_fact（ExtNotStarted / ExtRunning / ExtExited）は照合まで Shell から区別不可（old_run_knowledge = KnowUnknown）。
  action seedUnknownOldLaunch(extFact: ExternalFact): bool = all {
    phase == PhaseIdle,
    current_gen == 1,
    requests_by_gen.get(1) == 0,
    phase' = PhaseHeld,
    current_gen' = 1,
    pending_delivery_key' = 1,
    external_fact' = extFact,
    knowledge' = KnowUnknown,
    old_run_knowledge' = KnowUnknown,
    gen1_restart_unreconciled' = false,
    reassign_allowed' = false,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = if (extFact == ExtNotStarted) None else Some(1),
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = None,
    reopened_db_dispatch' = None,
    reopened_db_key' = None,
    committed_gens' = Set(),
    requests_by_gen' = Map(1 -> 1, 2 -> 0),
    actual_starts_by_gen' = Map(1 -> (if (extFact == ExtNotStarted) 0 else 1), 2 -> 0),
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = false,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = true,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 1：旧起動の照合が未完了（Orca 照合不可）なら保留を維持する。
  action holdUnknownStart: bool = all {
    phase == PhaseHeld,
    old_run_knowledge == KnowUnknown,
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = KnowUnknown,
    old_run_knowledge' = KnowUnknown,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = false,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 1/2：旧 Run を自動照合する。Orca 1.4.309 契約①により一覧不在（ExtNotStarted）は未起動の証明にならないため、
  // 自動照合では KnowUnknown（Unconfirmed）のまま保留し、生存・終了のみ反映する（Issue #73 案 1）。
  action reconcileOldRun: bool = {
    val resolved = match external_fact {
      | ExtNotStarted => KnowUnknown
      | ExtRunning => KnowAlive
      | ExtExited => KnowExited
    }
    all {
      phase == PhaseHeld,
      old_run_knowledge == KnowUnknown,
      not(gen1_restart_unreconciled),
      phase' = PhaseHeld,
      current_gen' = current_gen,
      pending_delivery_key' = pending_delivery_key,
      external_fact' = external_fact,
      knowledge' = resolved,
      old_run_knowledge' = resolved,
      gen1_restart_unreconciled' = gen1_restart_unreconciled,
      reassign_allowed' = false,
      stop_requested' = stop_requested,
      stop_during_task_list' = stop_during_task_list,
      stop_during_worker_start' = stop_during_worker_start,
      requests_at_stop' = requests_at_stop,
      actual_starts_at_stop' = actual_starts_at_stop,
      external_dispatch' = external_dispatch,
      db_committed_gen' = db_committed_gen,
      db_committed_dispatch' = db_committed_dispatch,
      db_committed_key' = db_committed_key,
      persisted_unconfirmed_key' = persisted_unconfirmed_key,
      reopened_db_gen' = reopened_db_gen,
      reopened_db_dispatch' = reopened_db_dispatch,
      reopened_db_key' = reopened_db_key,
      committed_gens' = committed_gens,
      requests_by_gen' = requests_by_gen,
      actual_starts_by_gen' = actual_starts_by_gen,
      late_old_rejected_count' = late_old_rejected_count,
      restarts_before_commit' = restarts_before_commit,
      restarts_after_commit' = restarts_after_commit,
      redelivery_before_commit_count' = redelivery_before_commit_count,
      redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
      last_restart_found_running' = last_restart_found_running,
      redelivery_after_commit_count' = redelivery_after_commit_count,
      old_run_seeded' = old_run_seeded,
      operator_confirmed_not_started' = operator_confirmed_not_started,
      stop_unknown_active' = stop_unknown_active,
      stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
      stop_unknown_notified' = stop_unknown_notified,
      stop_show_checks' = stop_show_checks,
      stop_confirmed_exited' = stop_confirmed_exited,
    }
  }

  // シナリオ 2a / 2d（Issue #73 案 1a）：運用者が外部確認のうえ 1 件指定コマンド（confirm-not-started）を実行したときだけ
  // KnowNotStarted（未起動確認済み）へ遷移する。旧 Run 未確認（old_run_knowledge == KnowUnknown）に加え、
  // 同一 Run の再起動未照合（gen1_restart_unreconciled == true）からも未起動確定へ進める。
  action operatorConfirmNotStarted: bool = all {
    phase == PhaseHeld,
    (old_run_knowledge == KnowUnknown) or gen1_restart_unreconciled,
    external_fact == ExtNotStarted,
    not(operator_confirmed_not_started),
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = KnowNotStarted,
    old_run_knowledge' = KnowNotStarted,
    gen1_restart_unreconciled' = false,
    reassign_allowed' = false,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = true,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 6（Issue #73 契約②）：worker-stop が stop_unknown を返したら再停止せず、worker-show 監視と 1 回通知へ切り替える。
  action observeStopUnknown: bool = all {
    phase == PhaseHeld,
    old_run_knowledge == KnowAlive,
    not(stop_unknown_active),
    not(stop_confirmed_exited),
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = false,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = true,
    stop_worker_calls_after_unknown' = 0,
    stop_unknown_notified' = true,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = false,
  }

  // シナリオ 6（Issue #73 契約②）：stop_unknown 後は worker-stop を再送せず worker-show で終了を確認する。
  action monitorStopUnknown(exitedNow: bool): bool = all {
    phase == PhaseHeld,
    stop_unknown_active,
    not(stop_confirmed_exited),
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = if (exitedNow) ExtExited else external_fact,
    knowledge' = if (exitedNow) KnowExited else knowledge,
    old_run_knowledge' = if (exitedNow) KnowExited else old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = false,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = not(exitedNow),
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks + 1,
    stop_confirmed_exited' = exitedNow,
  }

  // シナリオ 2：旧担当の未起動または停止を確認済みかつ再起動未照合配送がない場合のみ、新世代（gen=2）への再割当を許可する。
  action allowReassign: bool = all {
    phase == PhaseHeld or phase == PhaseTaskListing,
    old_run_knowledge == KnowNotStarted or old_run_knowledge == KnowExited,
    not(gen1_restart_unreconciled),
    knowledge == KnowNotStarted or knowledge == KnowExited,
    not(reassign_allowed),
    db_committed_dispatch == None,
    not(stop_requested),
    requests_by_gen.get(1) > 0,
    current_gen == 1,
    phase' = PhaseIdle,
    current_gen' = 2,
    pending_delivery_key' = 2,
    external_fact' = ExtNotStarted,
    knowledge' = old_run_knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = false,
    reassign_allowed' = true,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = None,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = false,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // 起動前照合（task-list）を開始する。
  action beginTaskList(gen: Gen): bool = all {
    phase == PhaseIdle,
    gen == current_gen,
    not(stop_requested),
    (gen == 1) or reassign_allowed,
    phase' = PhaseTaskListing,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // 遷移 1/3（外部起動要求）：task-list 完了後、停止要求がなければ worker-start を送信する。
  // DB 確定前の再起動（未起動確認後）からの再配送であれば、実際の再送信時点で redelivery_before_commit_count を +1 する。
  action requestStart(gen: Gen): bool = all {
    phase == PhaseTaskListing,
    gen == current_gen,
    not(stop_requested),
    not(committed_gens.contains(gen)),
    (gen == 1) or reassign_allowed,
    phase' = PhaseWorkerStarting,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen.put(gen, requests_by_gen.get(gen) + 1),
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = if (restarts_before_commit > 0 and requests_by_gen.get(gen) > 0)
      redelivery_before_commit_count + 1
    else
      redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // 遷移 2/3（外部結果判明）：worker-start の応答が判明する（停止要求後でも着手済みは完了させる）。
  action resolveExternalStart(gen: Gen): bool = all {
    phase == PhaseWorkerStarting,
    gen == current_gen,
    phase' = PhaseStartOutcomeKnown,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = ExtRunning,
    knowledge' = KnowStarted,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = Some(gen),
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen.put(gen, actual_starts_by_gen.get(gen) + 1),
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // 遷移 3/3（SQLite 確定）：判明した外部起動結果を SQLite へ永続化する。
  action commitDeliveryToDb(gen: Gen): bool = all {
    phase == PhaseStartOutcomeKnown,
    gen == current_gen,
    external_dispatch == Some(gen),
    phase' = PhaseCommitted,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = Some(gen),
    db_committed_dispatch' = Some(gen),
    db_committed_key' = Some(pending_delivery_key),
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens.union(Set(gen)),
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 2：遅れた旧世代の結果が到着しても現世代の DB 確定を変更せず拒否する。
  action deliverLateOldResult(oldGen: Gen): bool = all {
    oldGen < current_gen,
    db_committed_gen == Some(current_gen),
    phase == PhaseCommitted,
    phase' = phase,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count + 1,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 3a：外部結果判明前・DB 確定前にプロセスが再起動する（外部で実起動済みか未起動かを extAlreadyStarted で表す）。
  action restartBeforeDbCommit(extAlreadyStarted: bool): bool = all {
    phase == PhaseWorkerStarting,
    db_committed_dispatch == None,
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = if (extAlreadyStarted) ExtRunning else ExtNotStarted,
    knowledge' = KnowUnknown,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = (gen1_restart_unreconciled or (current_gen == 1)),
    reassign_allowed' = reassign_allowed,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = None,
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = if (extAlreadyStarted and actual_starts_by_gen.get(current_gen) == 0)
      actual_starts_by_gen.put(current_gen, 1)
    else
      actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit + 1,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_before_commit_count,
    last_restart_found_running' = extAlreadyStarted,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 3c：外部結果判明後・DB 確定前（PhaseStartOutcomeKnown）に異常終了し再起動する。
  // 外部実起動は既に resolveExternalStart で計上済みのため actual_starts_by_gen を再加算しない（REQ-WS-033）。
  action restartAfterExternalOutcomeBeforeDbCommit: bool = all {
    phase == PhaseStartOutcomeKnown,
    db_committed_dispatch == None,
    external_dispatch == Some(current_gen),
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = ExtRunning,
    knowledge' = KnowUnknown,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = (gen1_restart_unreconciled or (current_gen == 1)),
    reassign_allowed' = reassign_allowed,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = external_dispatch,
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit + 1,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_before_commit_count,
    last_restart_found_running' = true,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 3a/3b/3c/5b/5d/5e：DB 確定前の再起動後に外部一覧の印を照合する（REQ-WS-033）。
  // 観測可能な markerVisible のみで分岐する（markerVisible => external_fact == ExtRunning）。
  // 印が見えない（markerVisible == false）間は外部の実起動状態によらず PhaseHeld のまま保留し、
  // 同一配送キー・起動要求数 0 増・再割当禁止を維持する。
  action reconcilePendingCommit(markerVisible: bool): bool = all {
    phase == PhaseHeld,
    knowledge == KnowUnknown,
    restarts_before_commit > 0,
    markerVisible implies (external_fact == ExtRunning),
    phase' = if (markerVisible) PhaseStartOutcomeKnown else PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = if (markerVisible) KnowStarted else KnowUnknown,
    old_run_knowledge' = if (current_gen == 1 and markerVisible) KnowAlive else old_run_knowledge,
    gen1_restart_unreconciled' = if (current_gen == 1 and markerVisible) false else gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = if (markerVisible) Some(current_gen) else None,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 3b：DB 確定後の再起動では確定済み配送を再要求せず整合を保つ。
  action restartAfterDbCommit: bool = all {
    phase == PhaseCommitted,
    db_committed_dispatch != None,
    phase' = PhaseCommitted,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = db_committed_gen,
    reopened_db_dispatch' = db_committed_dispatch,
    reopened_db_key' = db_committed_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit + 1,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = false,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 4/5：task-list 中・worker-start 中・外部結果判明後（DB 確定前）・未確定配送の保留中に停止要求を受信する。
  action requestStop: bool = all {
    phase == PhaseTaskListing
      or phase == PhaseWorkerStarting
      or phase == PhaseStartOutcomeKnown
      or (phase == PhaseHeld and db_committed_dispatch == None and requests_by_gen.get(current_gen) > 0),
    not(stop_requested),
    phase' = phase,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = true,
    stop_during_task_list' = (stop_during_task_list or (phase == PhaseTaskListing)),
    stop_during_worker_start' = (
      stop_during_worker_start
        or (phase == PhaseWorkerStarting)
        or (phase == PhaseStartOutcomeKnown)
        or (phase == PhaseHeld and db_committed_dispatch == None and requests_by_gen.get(current_gen) > 0)
    ),
    requests_at_stop' = requests_by_gen.get(current_gen),
    actual_starts_at_stop' = actual_starts_by_gen.get(current_gen),
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 4：task-list 中に停止要求を受けた場合、worker-start を開始せず停止する。
  action abortBeforeWorkerStart: bool = all {
    phase == PhaseTaskListing,
    stop_requested,
    phase' = PhaseStopped,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 5a：worker-start 開始後の停止要求で既知の結果を SQLite へ確定完了した後に停止する。
  action finishStopAfterCommit: bool = all {
    phase == PhaseCommitted,
    stop_requested,
    db_committed_dispatch != None,
    phase' = PhaseStopped,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = None,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 5b/5d/5e：worker-start 開始後または未確定配送の保留中に停止要求を受け成否が不明なまま停止する場合、
  // 次回照合に必要な配送識別子（pending_delivery_key）を SQLite へ永続保持して停止する（REQ-WS-033）。
  action finishStopPreservingUnconfirmed: bool = all {
    (phase == PhaseWorkerStarting)
      or (phase == PhaseHeld and db_committed_dispatch == None and requests_by_gen.get(current_gen) > 0),
    stop_requested,
    db_committed_dispatch == None,
    external_dispatch == None,
    phase' = PhaseStopped,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = KnowUnknown,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = Some(pending_delivery_key),
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 5b：成否不明のまま永続保持して停止した配送を、再起動後に同一配送識別子で次回照合へ引き継ぐ（REQ-WS-033）。
  // persisted_unconfirmed_key は DB 確定時まで保持し、照合前に再停止・再起動しても同一キーで再開できる。
  action restartFromStoppedUnconfirmed(extAlreadyStarted: bool): bool = all {
    phase == PhaseStopped,
    persisted_unconfirmed_key == Some(pending_delivery_key),
    db_committed_dispatch == None,
    (external_fact == ExtRunning) implies extAlreadyStarted,
    phase' = PhaseHeld,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = if (extAlreadyStarted) ExtRunning else ExtNotStarted,
    knowledge' = KnowUnknown,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = (gen1_restart_unreconciled or (current_gen == 1)),
    reassign_allowed' = reassign_allowed,
    stop_requested' = false,
    stop_during_task_list' = false,
    stop_during_worker_start' = false,
    requests_at_stop' = 0,
    actual_starts_at_stop' = 0,
    external_dispatch' = None,
    db_committed_gen' = None,
    db_committed_dispatch' = None,
    db_committed_key' = None,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = reopened_db_gen,
    reopened_db_dispatch' = reopened_db_dispatch,
    reopened_db_key' = reopened_db_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = if (extAlreadyStarted and actual_starts_by_gen.get(current_gen) == 0)
      actual_starts_by_gen.put(current_gen, 1)
    else
      actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit + 1,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_before_commit_count,
    last_restart_found_running' = extAlreadyStarted,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // シナリオ 5a：停止後に SQLite を再オープンして確定済みの結果・配送識別子を読み出す。
  action reopenDbAfterStop: bool = all {
    phase == PhaseStopped,
    db_committed_dispatch != None,
    phase' = PhaseStopped,
    current_gen' = current_gen,
    pending_delivery_key' = pending_delivery_key,
    external_fact' = external_fact,
    knowledge' = knowledge,
    old_run_knowledge' = old_run_knowledge,
    gen1_restart_unreconciled' = gen1_restart_unreconciled,
    reassign_allowed' = reassign_allowed,
    stop_requested' = stop_requested,
    stop_during_task_list' = stop_during_task_list,
    stop_during_worker_start' = stop_during_worker_start,
    requests_at_stop' = requests_at_stop,
    actual_starts_at_stop' = actual_starts_at_stop,
    external_dispatch' = external_dispatch,
    db_committed_gen' = db_committed_gen,
    db_committed_dispatch' = db_committed_dispatch,
    db_committed_key' = db_committed_key,
    persisted_unconfirmed_key' = persisted_unconfirmed_key,
    reopened_db_gen' = db_committed_gen,
    reopened_db_dispatch' = db_committed_dispatch,
    reopened_db_key' = db_committed_key,
    committed_gens' = committed_gens,
    requests_by_gen' = requests_by_gen,
    actual_starts_by_gen' = actual_starts_by_gen,
    late_old_rejected_count' = late_old_rejected_count,
    restarts_before_commit' = restarts_before_commit,
    restarts_after_commit' = restarts_after_commit,
    redelivery_before_commit_count' = redelivery_before_commit_count,
    redelivery_count_at_last_restart' = redelivery_count_at_last_restart,
    last_restart_found_running' = last_restart_found_running,
    redelivery_after_commit_count' = redelivery_after_commit_count,
    old_run_seeded' = old_run_seeded,
    operator_confirmed_not_started' = operator_confirmed_not_started,
    stop_unknown_active' = stop_unknown_active,
    stop_worker_calls_after_unknown' = stop_worker_calls_after_unknown,
    stop_unknown_notified' = stop_unknown_notified,
    stop_show_checks' = stop_show_checks,
    stop_confirmed_exited' = stop_confirmed_exited,
  }

  // ===========================================================================
  // 5. ステップ（nondet は各ブランチ内へ局所化）
  // ===========================================================================
  action step: bool = any {
    {
      nondet extFact = Set(ExtNotStarted, ExtRunning, ExtExited).oneOf()
      seedUnknownOldLaunch(extFact)
    },
    holdUnknownStart,
    reconcileOldRun,
    operatorConfirmNotStarted,
    observeStopUnknown,
    {
      nondet exitedNow = Set(true, false).oneOf()
      monitorStopUnknown(exitedNow)
    },
    allowReassign,
    {
      nondet gen = GENS.oneOf()
      beginTaskList(gen)
    },
    {
      nondet gen = GENS.oneOf()
      requestStart(gen)
    },
    {
      nondet gen = GENS.oneOf()
      resolveExternalStart(gen)
    },
    {
      nondet gen = GENS.oneOf()
      commitDeliveryToDb(gen)
    },
    {
      nondet oldGen = Set(1).oneOf()
      deliverLateOldResult(oldGen)
    },
    {
      nondet extAlreadyStarted = Set(true, false).oneOf()
      restartBeforeDbCommit(extAlreadyStarted)
    },
    restartAfterExternalOutcomeBeforeDbCommit,
    {
      nondet markerVisible = Set(true, false).oneOf()
      reconcilePendingCommit(markerVisible)
    },
    restartAfterDbCommit,
    requestStop,
    abortBeforeWorkerStart,
    finishStopAfterCommit,
    finishStopPreservingUnconfirmed,
    {
      nondet extAlreadyStarted = Set(true, false).oneOf()
      restartFromStoppedUnconfirmed(extAlreadyStarted)
    },
    reopenDbAfterStop,
  }

  // ===========================================================================
  // 6. 安全性不変条件（Veil 規則に従い `invariant` ではなく `inv` / `*Inv` を使用）
  // ===========================================================================

  // シナリオ 1：旧 Run の照合前（KnowUnknown）・旧担当生存確認後（KnowAlive）・
  // および世代 1 の確定前再起動が未照合の間（gen1_restart_unreconciled）は新世代（gen=2）の要求・実起動が 0（REQ-WS-033）。
  val noNewGenBeforeReconcileOrWhileOldAliveInv: bool =
    (old_run_knowledge == KnowUnknown or old_run_knowledge == KnowAlive or gen1_restart_unreconciled) implies (
      requests_by_gen.get(2) == 0 and actual_starts_by_gen.get(2) == 0
    )

  // シナリオ 2：新世代（gen=2）の DB 確定後、遅れた旧世代の結果で確定内容が上書きされない（REQ-WS-018, REQ-WS-019）。
  val lateOldResultNeverOverwritesCurrentCommitInv: bool =
    committed_gens.contains(2) implies (
      db_committed_gen == Some(2)
        and db_committed_dispatch == Some(2)
        and db_committed_key == Some(2)
    )

  // シナリオ 3：DB 確定後の再要求 0、確定済み配送の配送識別子一致、外部実起動済みの再起動での追加再配送 0、同一世代実起動上限 1（REQ-WS-020, REQ-WS-033）。
  val restartCommitConsistencyInv: bool = and {
    redelivery_after_commit_count == 0,
    (db_committed_dispatch != None) implies (db_committed_key == Some(pending_delivery_key)),
    last_restart_found_running implies (
      redelivery_before_commit_count == redelivery_count_at_last_restart
    ),
    actual_starts_by_gen.get(1) <= 1,
    actual_starts_by_gen.get(2) <= 1,
  }

  // シナリオ 4：task-list 中の停止要求後は現世代の新規要求・実起動が増えず（差分 0）、DB に新規起動確定なし（REQ-WS-033）。
  val noStartAfterStopDuringTaskListInv: bool =
    stop_during_task_list implies (
      requests_by_gen.get(current_gen) == requests_at_stop
        and actual_starts_by_gen.get(current_gen) == actual_starts_at_stop
        and db_committed_dispatch == None
    )

  // シナリオ 5：worker-start 開始後の停止要求で停止するとき、停止時点以降に新規起動要求が増えず、
  // 既知の外部起動結果（external_dispatch == Some(current_gen)）がある場合は SQLite 確定を必須とし、
  // 結果不明（external_dispatch == None）の場合に限って未確定配送キーの永続保持での停止を許可する（REQ-WS-033）。
  val startedWorkPersistedOnStopInv: bool =
    (stop_during_worker_start and phase == PhaseStopped) implies (
      requests_by_gen.get(current_gen) == requests_at_stop
        and (
          if (external_dispatch == Some(current_gen)) {
            db_committed_dispatch != None
              and db_committed_gen == Some(current_gen)
              and db_committed_key == Some(pending_delivery_key)
          } else {
            (db_committed_dispatch != None
              and db_committed_gen == Some(current_gen)
              and db_committed_key == Some(pending_delivery_key))
            or (persisted_unconfirmed_key == Some(pending_delivery_key))
          }
        )
    )

  // シナリオ 1/2（Issue #73 案 1＋案 1a）：送信済み旧起動を未起動確定（KnowNotStarted）とするには運用者の明示確認が必須。
  val noAutoNotStartedWithoutOperatorConfirmInv: bool =
    (old_run_seeded and old_run_knowledge == KnowNotStarted) implies operator_confirmed_not_started

  // シナリオ 6（Issue #73 契約②）：stop_unknown 発生後は worker-stop を再実行せず、通知済みで worker-show 監視のみ行う。
  val noRepeatStopAfterStopUnknownInv: bool = and {
    stop_worker_calls_after_unknown == 0,
    stop_unknown_active implies stop_unknown_notified,
  }

  val inv: bool = and {
    noNewGenBeforeReconcileOrWhileOldAliveInv,
    lateOldResultNeverOverwritesCurrentCommitInv,
    restartCommitConsistencyInv,
    noStartAfterStopDuringTaskListInv,
    startedWorkPersistedOnStopInv,
    noAutoNotStartedWithoutOperatorConfirmInv,
    noRepeatStopAfterStopUnknownInv,
  }

  run initInvTest = init.expect(inv)
}
