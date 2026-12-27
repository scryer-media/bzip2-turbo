//! Block-bounded BZip2 writing.
// Translation of BZip2Encoder.cpp from 7-Zip, LGPL-2.1-or-later.
// https://github.com/ip7z/7zip/blob/9128b80e3a471108678e2b3ec3c985861c8d7b0f/CPP/7zip/Compress/BZip2Encoder.cpp
// Changes: safe Rust ownership, incremental Write interface, bounded ordered workers.

#[cfg(test)]
mod baseline;
mod entropy;
mod flag_sort;
mod induced_sort;
mod marked_sort;
mod slot;
#[cfg(test)]
mod sort;
mod trial;

#[cfg(test)]
use baseline::{Bits, codes, encode_symbols, lengths, symbols, tables};
pub use slot::Encoder;

/// Native compression settings; results are written in input order.
///
/// Defaults are level five, one thread and level-selected block size/pass count.
/// These settings follow the 7-Zip encoder rather than the compatibility
/// [`crate::Compression`] block-size mapping.
#[derive(Clone, Debug)]
pub struct EncoderOptions {
    /// Compression level, clamped to zero through nine.
    /// Zero still emits compressed BZip2 data; it is not a stored-data mode.
    pub level: u32,
    /// Compression threads, clamped to 1..=64. One encodes every block on
    /// the calling thread. N above one starts up to N worker threads, as
    /// blocks arrive, that each encode whole blocks; the calling thread then
    /// only reads input, run-length encodes it into blocks and writes the
    /// encoded blocks in input order. At most N threads encode at once:
    /// while the encoder drains its last blocks, budget no block is using
    /// encodes the halves of recursive trials on short-lived helper threads.
    /// WebAssembly targets always use one thread.
    pub threads: usize,
    /// Requested block size in bytes, rounded down to a 100,000-byte step.
    /// `None` selects 100,000 bytes at levels zero/one, 300,000 at two,
    /// 500,000 at three, 700,000 at four, and 900,000 at five through nine.
    /// Explicit sizes are clamped to `1..=9` steps. This bounds the run-encoded
    /// block, not necessarily the number of original input bytes.
    pub block_size: Option<u32>,
    /// Recursive block optimization passes, clamped to 1..=10.
    /// `None` selects two passes at levels seven and eight and one at all
    /// other levels, so level nine's default output equals level five's.
    /// 7-Zip runs seven at level nine; `Some(7)` reproduces its level-nine
    /// output.
    pub passes: Option<u32>,
}

impl Default for EncoderOptions {
    fn default() -> Self {
        Self {
            level: 5,
            threads: 1,
            block_size: None,
            passes: None,
        }
    }
}

fn repeated_prefix(input: &[u8], byte: u8) -> usize {
    let repeated = u64::from_ne_bytes([byte; 8]);
    let mut position = 0;
    while position + 8 <= input.len() {
        if u64::from_ne_bytes(input[position..position + 8].try_into().unwrap()) != repeated {
            break;
        }
        position += 8;
    }
    while position < input.len() && input[position] == byte {
        position += 1;
    }
    position
}

fn find_and_move(alphabet: &mut [u64; 32], byte: u8) -> usize {
    let repeated = u64::from(byte) * 0x0101010101010101;
    let mut carry = u64::from(byte);
    // Cheap word probes cover the first 16 positions on SIMD128, and
    // the entire alphabet on other targets.
    let words = if cfg!(all(target_arch = "wasm32", target_feature = "simd128")) {
        2
    } else {
        32
    };
    for (index, entry) in alphabet[..words].iter_mut().enumerate() {
        let previous = *entry;
        let different = previous ^ repeated;
        let matches = different.wrapping_sub(0x0101010101010101) & !different & 0x8080808080808080;
        if matches != 0 {
            let offset = matches.trailing_zeros() / 8;
            let mask = u64::MAX >> (56 - offset * 8);
            *entry = (previous & !mask) | (((previous << 8) | carry) & mask);
            return index * 8 + offset as usize;
        }
        *entry = (previous << 8) | carry;
        carry = previous >> 56;
    }
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use core::arch::wasm32::*;

        // Each missed group takes the previous group's last byte into
        // lane zero. On a hit, shift only through the first matching lane.
        let needle = u8x16_splat(byte);
        let mut previous = u8x16_splat(carry as u8);
        let lanes = u8x16(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
        for (index, pair) in alphabet[words..]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .enumerate()
        {
            let block = u64x2(pair[0], pair[1]);
            let hits = u8x16_eq(block, needle);
            let shifted =
                u8x16_shuffle::<15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30>(
                    previous, block,
                );
            if v128_any_true(hits) {
                let offset = u8x16_bitmask(hits).trailing_zeros() as u8;
                let moved = v128_bitselect(shifted, block, u8x16_le(lanes, u8x16_splat(offset)));
                *pair = [
                    u64x2_extract_lane::<0>(moved),
                    u64x2_extract_lane::<1>(moved),
                ];
                return 16 + index * 16 + usize::from(offset);
            }
            *pair = [
                u64x2_extract_lane::<0>(shifted),
                u64x2_extract_lane::<1>(shifted),
            ];
            previous = block;
        }
    }
    unreachable!("BZip2 MTF input belongs to its byte alphabet")
}

fn block_crc(input: &[u8]) -> u32 {
    let mut crc = crc_turbo::Digest::new(crc_turbo::CrcAlgorithm::Crc32Bzip2);
    let mut position = 0;
    let mut literals = 0;
    while position < input.len() {
        let start = position;
        let byte = input[position];
        let mut count = 1;
        position += 1;
        while count < 4 && position < input.len() && input[position] == byte {
            count += 1;
            position += 1;
        }
        if count == 4 {
            if literals != start {
                crc.update(&input[literals..start]);
            }
            count += usize::from(input[position]);
            position += 1;
            crc.update(&[byte; 259][..count]);
            literals = position;
        }
    }
    if literals != input.len() {
        crc.update(&input[literals..]);
    }
    crc.finalize() as u32
}
