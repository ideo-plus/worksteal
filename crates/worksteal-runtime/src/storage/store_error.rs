//! `SqliteStore` の失敗理由。

use core::fmt;

/// 永続化層の失敗。`exit_code` が 3 のものは起動時に Fail-First で停止する。
#[derive(Debug)]
pub enum StoreError {
  /// 旧ワーカーの不在または終了を確かめられなかったため、回復を保留した。
  RecoveryHeld(String),
  /// SQLite が返したエラー（制約・トリガ違反を含む）。
  Sqlite(rusqlite::Error),
  /// DB ファイルの親ディレクトリを作れなかった。
  Io(std::io::Error),
  /// `journal_mode=WAL` が有効にならなかった。
  WalUnavailable {
    /// SQLite が返した `journal_mode`。
    mode: String,
  },
  /// 設定した PRAGMA を読み戻すと値が違った。
  PragmaMismatch {
    /// PRAGMA 名。
    pragma: &'static str,
    /// 期待した値。
    expected: i64,
    /// 読み戻した値。
    actual: i64,
  },
  /// `application_id`・`user_version` が `worksteal` のものではない。
  ForeignDatabase {
    /// 読んだ `application_id`。
    application_id: i64,
    /// 読んだ `user_version`。
    user_version: i64,
  },
  /// 本体のない非空 WAL を検出した。
  IncompleteWal,
  /// スキーマが `SCHEMA_DDL` と一致しない（`STORE_SCHEMA_MISMATCH`）。
  SchemaMismatch,
  /// 列の値がドメインの値域外（破損）。
  Corrupt {
    /// 表と列。
    column: &'static str,
    /// 読んだ値。
    value: String,
  },
  /// 書き込む値が SQLite の `INTEGER`（`i64`）に収まらない。
  OutOfRange {
    /// 列。
    column: &'static str,
  },
  /// ドメインのキーに対応する外部識別子が見つからない。
  UnknownKey {
    /// キーの種類と値。
    key: String,
  },
  /// `PreparedStep` の基点が DB のコミット済みステップ数と一致しない（別の書き込みが先に入った）。
  StaleStep {
    /// `PreparedStep` の基点。
    expected: u64,
  },
  /// `PreparedStep` を準備したゲートウェイが、このストアから復元したものではない。
  ForeignStep,
  /// Outbox のペイロードを JSON にできなかった。保存値を写す `serde_json` の文は持たず、種類と位置だけを残す。
  Payload {
    /// 失敗の種類（`Data` は型・値の食い違い）。
    category: serde_json::error::Category,
    /// 行。
    line: usize,
    /// 列。
    column: usize,
  },
}

impl StoreError {
  /// プロセスの終了コード（起動を止める破損・不一致は 3、その他は 1）。
  pub const fn exit_code(&self) -> u8 {
    match self {
      | Self::ForeignDatabase { .. }
      | Self::IncompleteWal
      | Self::SchemaMismatch
      | Self::Corrupt { .. }
      | Self::WalUnavailable { .. }
      | Self::PragmaMismatch { .. } => 3,
      | _ => 1,
    }
  }
}

impl fmt::Display for StoreError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      | Self::RecoveryHeld(reason) => f.write_str(reason),
      | Self::Sqlite(e) => write!(f, "sqlite: {e}"),
      | Self::Io(e) => write!(f, "io: {e}"),
      | Self::WalUnavailable { mode } => write!(f, "journal_mode=WAL is unavailable (got `{mode}`)"),
      | Self::PragmaMismatch { pragma, expected, actual } => {
        write!(f, "PRAGMA {pragma} reads back {actual}, expected {expected}")
      },
      | Self::ForeignDatabase { application_id, user_version } => {
        write!(f, "not a worksteal database (application_id={application_id:#x}, user_version={user_version})")
      },
      | Self::IncompleteWal => f.write_str("STORE_INCOMPLETE_WAL: nonempty WAL with empty or missing database"),
      | Self::SchemaMismatch => f.write_str("STORE_SCHEMA_MISMATCH: schema differs from the expected DDL"),
      | Self::Corrupt { column, value } => write!(f, "corrupt value `{value}` in `{column}`"),
      | Self::OutOfRange { column } => write!(f, "value for `{column}` exceeds SQLite INTEGER range"),
      | Self::UnknownKey { key } => write!(f, "no external id is interned for {key}"),
      | Self::StaleStep { expected } => write!(f, "prepared step is based on commit {expected}, which is not current"),
      | Self::ForeignStep => f.write_str("prepared step belongs to a gateway hydrated from another store"),
      | Self::Payload { category, line, column } => {
        write!(f, "outbox payload: {category:?} error at line {line} column {column}")
      },
    }
  }
}

impl StoreError {
  /// `serde_json` の失敗を、保存値を含まない形にする。
  pub(crate) fn payload(error: &serde_json::Error) -> Self {
    Self::Payload { category: error.classify(), line: error.line(), column: error.column() }
  }
}

impl std::error::Error for StoreError {
  fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
    match self {
      | Self::Sqlite(e) => Some(e),
      | Self::Io(e) => Some(e),
      | _ => None,
    }
  }
}

impl From<rusqlite::Error> for StoreError {
  fn from(error: rusqlite::Error) -> Self {
    Self::Sqlite(error)
  }
}
