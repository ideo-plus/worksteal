//! 判定不能の理由。`truncates` が真の理由ではハーネスが Rust に同じ入力を送れない（または送った結果が Quint の
//! 選択と比べられない）ので、そのトレースの残りのステップも判定不能として数える。

/// 判定不能の理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Undecidable {
  /// Quint のキー重複：Rust はタスクのキーを核が発行するので、既存のキーでの投入という入力がない（送らない）。
  DuplicateKeyIssuedByCore,
  /// Quint の Issue は全リポジトリ共通の空間、Rust（GitHub）はリポジトリごと。別リポジトリとの衝突は Rust では衝突しない（送らない）。
  CrossRepoIssueNamespace,
  /// PR も同じ（送らない）。
  CrossRepoPrNamespace,
  /// Quint は報告者のワーカー ID も照合するが、Rust の報告は世代だけで担当を特定する（送らない）。
  WorkerIdentityImpliedByEpoch,
  /// Quint の 1 タスク単位の action に当たる Rust の入力は全タスクを一括で動かすタイマーで、対象が 1 つに定まらない。
  BatchGranularity,
  /// D9：Quint は他ワーカーの deque のタスクも全体の優先順で選ぶ（Q20 未決）。
  D9OtherDequeHigherTier,
  /// D4：Rust の MQ 脱落は `Cooldown` を経由し、待ち時間が明けていない（Q14 未決）。
  D4CooldownPending,
  /// 同じ tier のタスクのうち、Quint と Rust が別のものを選んだ（順序の規則は仕様にない）。
  SameTierTieBreak,
  /// 副コーパスの `observeGitHub` の種類が次状態から定まらない。
  ObsKindAmbiguous,
  /// Quint は PR のないタスクのマージを観測できるが、Rust の観測は PR で持ち主を引く。
  MergedWithoutPr,
  /// Quint が状態を変えない（`ObsPrOpen` は観測の順序だけ進める、または捨てる）PR のないタスクの観測。Rust の観測は
  /// PR で持ち主を引くので送る入力がない（送らない。比べる状態はどちらも変わらない）。
  ObservationWithoutPr,
  /// Quint で処理済みの `webhook_id` だが、最初の配送を Rust へ送っていない（PR のないタスクの観測だった）ので、
  /// 同じ `delivery_id_hash` で再送して重複の判定を確かめられない（送らない）。
  UnsentDuplicateWebhook,
  /// Quint は Webhook の観測時刻より古いポーリングを捨てるが、その Webhook を Rust へ送っていないので Rust には
  /// 比べる Webhook の時刻がない（送らない）。
  StalePollWithoutRustWebhook,
  /// Quint の `promoteStalePr` は PR の紐付け時刻（`pr_opened_at`）から、Rust は PR の最終更新（`pr_updated_at`）から
  /// 無活動時間を数える。紐付けの後の観測で Rust の時計だけが進み、Rust では閾値に届いていない。
  StalePrInactivityClock,
  /// ラベル除外は Issue のラベルとして観測する。Issue のないタスク・閉じ確認待ちのタスクにはラベルの観測がない。
  LabelWithoutObservableIssue,
  /// 未 push 差分の引き継ぎに要る「旧ワーカーの終了」を旧世代の標本で示せない（旧ワーカーが別の世代を持つ）。
  PriorExitUnprovable,
  /// 再読込の縮小で Rust が Quint のワーカーに当たるスロットを捨てた（Quint のワーカーは固定の 3 本）。
  ReloadDroppedMappedSlot,
  /// Quint の `heartbeatObserveIdle` は無活動の閾値を見ないが、Rust の複合ハートビートは閾値超過を先に失効にする。
  IdleAfterInactivity,
  /// Quint は `MergeQueueRecovery` のタスクもローカル deque へ積めるが、Rust は全体キューでの最優先選択を守るため
  /// ローカル配置を拒否する（REQ-WS-013）。
  MqrLocalPush,
  /// Quint の `stealTask` の `oldWId` はモデルの引数で、Rust の割当の入力には旧担当の指定がない。
  OldWorkerNotAnInput,
  /// 打ち切りの後に残ったステップ。
  AfterTruncation,
}

impl Undecidable {
  /// 入力を送らない／比べられないので、以後の状態を比べられない。
  pub const fn truncates(self) -> bool {
    !matches!(
      self,
      Self::DuplicateKeyIssuedByCore
        | Self::CrossRepoIssueNamespace
        | Self::CrossRepoPrNamespace
        | Self::WorkerIdentityImpliedByEpoch
        | Self::OldWorkerNotAnInput
        | Self::ObservationWithoutPr
        | Self::UnsentDuplicateWebhook
        | Self::StalePollWithoutRustWebhook
    )
  }
}
