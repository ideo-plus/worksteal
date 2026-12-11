//! 時刻の読み取り口。

use worksteal_domain::TimestampSecs;

/// 壁時計。核へ渡す時刻を読むのはドライバだけで、核には値として渡す。
///
/// 例外として、GitHub アダプタ（`GitHubGraphQlAdapter`）は自分の時計を読む。用途はレート制限の窓の期限判断と、
/// 観測 DTO の `fetch_started_at` に限る。
pub trait ClockPort {
  /// 壁時計の秒（UNIX 時刻）。後退しうるので、ドライバは直前に渡した値で下限を取ってから核へ渡す。
  fn now_secs(&self) -> TimestampSecs;
  /// 壁時計のミリ秒。ULID 生成とログに使う。
  fn now_millis(&self) -> u64;
}
