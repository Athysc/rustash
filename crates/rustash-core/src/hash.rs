//! Content hashes in the form each destination reports them (plan §5.3):
//! BLAKE3 (local, hex), MD5 (Google Drive `md5Checksum`, lowercase hex) and
//! QuickXorHash (OneDrive `quickXorHash`, base64).

use crate::backend::HashKind;
use base64::Engine as _;
use md5::Digest as _;

/// Microsoft's QuickXorHash: a 160-bit rotating XOR of the content with the
/// length XORed into the last 8 bytes (reference: "QuickXorHash" in the
/// OneDrive API docs). Byte `k` of the input is XORed in at bit
/// `(11 * k) mod 160` of the 160-bit state, wrapping around; the state is
/// laid out as 20 little-endian bytes.
#[derive(Debug, Clone)]
pub struct QuickXor {
    /// Three cells, 64 + 64 + 32 bits, like the reference implementation.
    cells: [u64; 3],
    len: u64,
    /// Bit position for the next byte.
    shift: usize,
}

const WIDTH: usize = 160;
const SHIFT: usize = 11;

impl Default for QuickXor {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickXor {
    pub fn new() -> Self {
        Self {
            cells: [0; 3],
            len: 0,
            shift: 0,
        }
    }

    #[inline]
    fn xor_byte(&mut self, bit: usize, byte: u8) {
        let cell = bit / 64;
        let off = bit % 64;
        let cell_bits = if cell == 2 { 32 } else { 64 };
        let v = u64::from(byte);
        self.cells[cell] ^= v << off;
        if off + 8 > cell_bits {
            // The byte straddles into the next cell (cell 2 wraps to cell 0).
            let next = if cell == 2 { 0 } else { cell + 1 };
            self.cells[next] ^= v >> (cell_bits - off);
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        // Bytes 160 apart land on the same bit: fold them first (the reference's trick).
        let n = data.len();
        let mut bit = self.shift;
        for i in 0..n.min(WIDTH) {
            let mut b = 0u8;
            let mut j = i;
            while j < n {
                b ^= data[j];
                j += WIDTH;
            }
            self.xor_byte(bit, b);
            bit = (bit + SHIFT) % WIDTH;
        }
        self.shift = (self.shift + SHIFT * (n % WIDTH)) % WIDTH;
        self.len += n as u64;
    }

    /// The 20-byte digest.
    pub fn digest(&self) -> [u8; 20] {
        let mut out = [0u8; 20];
        out[..8].copy_from_slice(&self.cells[0].to_le_bytes());
        out[8..16].copy_from_slice(&self.cells[1].to_le_bytes());
        out[16..20].copy_from_slice(&self.cells[2].to_le_bytes()[..4]);
        for (i, b) in self.len.to_le_bytes().iter().enumerate() {
            out[12 + i] ^= b;
        }
        out
    }

    /// Base64, as OneDrive reports it.
    pub fn finish_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.digest())
    }
}

/// Streaming hasher for any [`HashKind`].
#[derive(Clone)]
pub enum Hasher {
    Blake3(Box<blake3::Hasher>),
    Md5(md5::Md5),
    QuickXor(QuickXor),
}

impl Hasher {
    pub fn new(kind: HashKind) -> Self {
        match kind {
            HashKind::Blake3 => Self::Blake3(Box::default()),
            HashKind::Md5 => Self::Md5(md5::Md5::new()),
            HashKind::QuickXor => Self::QuickXor(QuickXor::new()),
        }
    }

    pub fn update(&mut self, data: &[u8]) {
        match self {
            Self::Blake3(h) => {
                h.update(data);
            }
            Self::Md5(h) => h.update(data),
            Self::QuickXor(h) => h.update(data),
        }
    }

    /// Final value: BLAKE3 hex, MD5 lowercase hex, QuickXorHash base64.
    pub fn finish(self) -> String {
        match self {
            Self::Blake3(h) => h.finalize().to_hex().to_string(),
            Self::Md5(h) => h.finalize().iter().map(|b| format!("{b:02x}")).collect(),
            Self::QuickXor(h) => h.finish_base64(),
        }
    }
}

/// One-shot hash of a byte slice.
pub fn hash_bytes(kind: HashKind, data: &[u8]) -> String {
    let mut h = Hasher::new(kind);
    h.update(data);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    /// Straight from the definition: bit `(11k + b) mod 160` flips for each
    /// set bit `b` of byte `k`; then the length is XORed into bytes 12..20.
    fn naive_quickxor(data: &[u8]) -> [u8; 20] {
        let mut bits = [false; 160];
        for (k, &byte) in data.iter().enumerate() {
            for b in 0..8 {
                if byte >> b & 1 == 1 {
                    let i = (k * 11 + b) % 160;
                    bits[i] = !bits[i];
                }
            }
        }
        let mut out = [0u8; 20];
        for (i, &on) in bits.iter().enumerate() {
            if on {
                out[i / 8] |= 1 << (i % 8);
            }
        }
        for (i, b) in (data.len() as u64).to_le_bytes().iter().enumerate() {
            out[12 + i] ^= b;
        }
        out
    }

    #[test]
    fn quickxor_known_values() {
        assert_eq!(hash_bytes(HashKind::QuickXor, b""), "AAAAAAAAAAAAAAAAAAAAAAAAAAA=");
        // One byte at bit 0, length 1 in byte 12.
        let d = {
            let mut q = QuickXor::new();
            q.update(&[0xff]);
            q.digest()
        };
        assert_eq!(d[0], 0xff);
        assert_eq!(d[12], 1);
        assert_eq!(hash_bytes(HashKind::Md5, b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hash_bytes(HashKind::Md5, b""), "d41d8cd98f00b204e9800998ecf8427e");
    }

    proptest! {
        #[test]
        fn quickxor_matches_definition_in_any_chunking(
            data in proptest::collection::vec(any::<u8>(), 0..1200),
            cuts in proptest::collection::vec(0usize..1200, 0..6),
        ) {
            let mut q = QuickXor::new();
            let mut points: Vec<usize> = cuts.into_iter().map(|c| c.min(data.len())).collect();
            points.sort_unstable();
            let mut prev = 0;
            for p in points.into_iter().chain([data.len()]) {
                q.update(&data[prev..p]);
                prev = p;
            }
            prop_assert_eq!(q.digest(), naive_quickxor(&data));
        }
    }
}
