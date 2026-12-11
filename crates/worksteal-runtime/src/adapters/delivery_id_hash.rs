//! `X-GitHub-Delivery` の重複排除キー。

use sha2::{Digest, Sha256};

/// `SHA-256(delivery_id)` の先頭 8 バイトをビッグエンディアンの `u64` にする。
///
/// 重複排除の記録は再起動をまたいで残るので、プロセスごとに鍵が変わるハッシュ（`DefaultHasher`）は使わない。
pub fn delivery_id_hash(delivery_id: &str) -> u64 {
  let digest = Sha256::digest(delivery_id.as_bytes());
  let mut head = [0u8; 8];
  for (slot, byte) in head.iter_mut().zip(digest.iter()) {
    *slot = *byte;
  }
  u64::from_be_bytes(head)
}

#[cfg(test)]
mod tests {
  use proptest::prelude::*;

  use super::delivery_id_hash;

  #[test]
  fn matches_the_first_eight_bytes_of_sha256() {
    // SHA-256("abc") = ba7816bf 8f01cfea ...
    assert_eq!(delivery_id_hash("abc"), 0xba78_16bf_8f01_cfea);
    // SHA-256("") = e3b0c442 98fc1c14 ...
    assert_eq!(delivery_id_hash(""), 0xe3b0_c442_98fc_1c14);
  }

  proptest! {
    #[test]
    fn is_deterministic(id in "[0-9A-Za-z-]{1,64}") {
      prop_assert_eq!(delivery_id_hash(&id), delivery_id_hash(&id.clone()));
    }
  }
}
