//! 6 ポートの実アダプタ。外部システムごとの子モジュールに分け、並行する実装が互いのファイルに触れないようにする。

mod git;
mod github;
mod host;
mod orca;
