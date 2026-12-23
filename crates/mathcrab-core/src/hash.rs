//! Cheap non-cryptographic hashing for identifier-keyed maps.

use std::hash::{BuildHasherDefault, Hasher};

/// Build-hasher for maps keyed by short identifiers.
pub(crate) type FastHash = BuildHasherDefault<IdentHasher>;

/// Multiply-rotate hasher (the `FxHash` construction).
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct IdentHasher(u64);

impl IdentHasher {
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for IdentHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (words, tail) = bytes.as_chunks::<8>();
        for word in words {
            self.mix(u64::from_le_bytes(*word));
        }
        if !tail.is_empty() {
            let mut word = 0;
            for &byte in tail {
                word = (word << 8) | u64::from(byte);
            }
            self.mix(word);
        }
    }

    #[inline]
    fn write_u8(&mut self, byte: u8) {
        self.mix(u64::from(byte));
    }

    #[inline]
    fn finish(&self) -> u64 {
        // Hash tables take the bucket from the low bits, which a multiply
        // mixes worst.
        self.0.rotate_left(26)
    }
}
