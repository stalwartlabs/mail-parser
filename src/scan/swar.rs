/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

const WIDE: usize = 16;
pub(crate) const WORD: usize = 8;
pub(crate) const LANES: u64 = 0x0101_0101_0101_0101;
pub(crate) const HIGH_BITS: u64 = 0x8080_8080_8080_8080;

#[inline(always)]
pub(crate) fn load(bytes: &[u8]) -> u64 {
    match bytes.first_chunk::<WORD>() {
        Some(word) => u64::from_le_bytes(*word),
        None => {
            let mut word = [0u8; WORD];
            if let Some(prefix) = word.get_mut(..bytes.len()) {
                prefix.copy_from_slice(bytes);
            }
            u64::from_le_bytes(word)
        }
    }
}

#[inline(always)]
pub(crate) fn splat(byte: u8) -> u64 {
    LANES * u64::from(byte)
}

#[inline(always)]
pub(crate) fn zero_bytes(word: u64) -> u64 {
    word.wrapping_sub(LANES) & !word & HIGH_BITS
}

#[inline(always)]
pub(crate) fn equal_bytes(word: u64, byte: u8) -> u64 {
    zero_bytes(word ^ splat(byte))
}

#[inline(always)]
pub(crate) fn bytes_below(word: u64, limit: u8) -> u64 {
    word.wrapping_sub(splat(limit)) & !word & HIGH_BITS
}

#[inline(always)]
pub(crate) fn first_byte(mask: u128) -> usize {
    (mask.trailing_zeros() / 8) as usize
}

#[inline]
pub(crate) fn is_ascii(bytes: &[u8]) -> bool {
    let high = if cfg!(not(target_arch = "x86_64")) || bytes.len() > 4 * WIDE {
        return bytes.is_ascii();
    } else if let (Some(head), Some(tail)) = (bytes.first_chunk(), bytes.last_chunk()) {
        union::<{ 2 * WIDE }>(head) | union::<{ 2 * WIDE }>(tail)
    } else if let (Some(head), Some(tail)) = (bytes.first_chunk(), bytes.last_chunk()) {
        u128::from_le_bytes(*head) | u128::from_le_bytes(*tail)
    } else if let (Some(head), Some(tail)) = (bytes.first_chunk(), bytes.last_chunk()) {
        u128::from(u64::from_le_bytes(*head) | u64::from_le_bytes(*tail))
    } else if let (Some(head), Some(tail)) = (bytes.first_chunk(), bytes.last_chunk()) {
        u128::from(u32::from_le_bytes(*head) | u32::from_le_bytes(*tail))
    } else {
        bytes.iter().fold(0, |all, &byte| all | u128::from(byte))
    };
    high & u128::from_le_bytes([0x80; WIDE]) == 0
}

#[inline(always)]
fn union<const N: usize>(bytes: &[u8; N]) -> u128 {
    bytes
        .as_chunks::<WIDE>()
        .0
        .iter()
        .fold(0, |all, chunk| all | u128::from_le_bytes(*chunk))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLES: usize = if cfg!(miri) { 1_000 } else { 100_000 };

    #[test]
    fn is_ascii_at_every_length() {
        for len in 0..=70 {
            let clean = vec![0x7f; len];
            assert!(super::is_ascii(&clean));
            for pos in 0..len {
                let mut bytes = clean.clone();
                bytes[pos] = 0x80;
                assert!(!super::is_ascii(&bytes), "{pos} of {len}");
            }
        }
    }

    #[test]
    fn masks_match_byte_tests() {
        let mut rng = crate::scan::tests::Rng(0x0123_4567_89ab_cdef);
        for _ in 0..SAMPLES {
            let bytes: [u8; WORD] = std::array::from_fn(|_| rng.below(256) as u8);
            let word = u64::from_le_bytes(bytes);
            let first = |mask: u64| (mask != 0).then(|| first_byte(mask.into()));
            assert_eq!(
                first(equal_bytes(word, b':')),
                bytes.iter().position(|&b| b == b':')
            );
            assert_eq!(
                first(bytes_below(word, 0x21)),
                bytes.iter().position(|&b| b < 0x21)
            );
        }
    }
}
