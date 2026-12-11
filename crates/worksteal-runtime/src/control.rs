//! 制御ソケット（Unix ドメインソケット、1 接続 1 要求の 1 行 JSON、`v = 1`）。

mod socket_path;

pub use socket_path::SocketPath;
