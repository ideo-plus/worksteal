//! 秘密値の保護（表示・直列化を持たず、破棄時にバッファを上書きする）。

mod secret_value;

pub use secret_value::SecretValue;
