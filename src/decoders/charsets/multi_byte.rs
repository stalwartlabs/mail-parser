/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs LLC <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use std::borrow::Cow;

#[cfg(feature = "full_encoding")]
use memchr::memchr_iter;

#[cfg(feature = "full_encoding")]
use encoding_rs::{
    BIG5, CoderResult, Decoder, EUC_JP, EUC_KR, Encoding, GB18030, GBK, IBM866, ISO_2022_JP,
    REPLACEMENT, SHIFT_JIS, X_MAC_CYRILLIC, X_USER_DEFINED,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MultiByte {
    ShiftJis,
    Big5,
    EucJp,
    EucKr,
    Gb18030,
    Gbk,
    Iso2022Jp,
    Ibm866,
    XMacCyrillic,
    XUserDefined,
    Replacement,
}

#[cfg(feature = "full_encoding")]
const MIN_ROOM: usize = 16;
#[cfg(feature = "full_encoding")]
const ESC: u8 = 0x1b;
#[cfg(feature = "full_encoding")]
const DESIGNATION_LEN: usize = 3;

#[cfg(feature = "full_encoding")]
impl MultiByte {
    fn encoding(self) -> &'static Encoding {
        match self {
            MultiByte::ShiftJis => SHIFT_JIS,
            MultiByte::Big5 => BIG5,
            MultiByte::EucJp => EUC_JP,
            MultiByte::EucKr => EUC_KR,
            MultiByte::Gb18030 => GB18030,
            MultiByte::Gbk => GBK,
            MultiByte::Iso2022Jp => ISO_2022_JP,
            MultiByte::Ibm866 => IBM866,
            MultiByte::XMacCyrillic => X_MAC_CYRILLIC,
            MultiByte::XUserDefined => X_USER_DEFINED,
            MultiByte::Replacement => REPLACEMENT,
        }
    }

    fn without_superseded_designations(self, bytes: &[u8]) -> Option<Vec<u8>> {
        if self != MultiByte::Iso2022Jp {
            return None;
        }
        let first = memchr_iter(ESC, bytes).find(|&at| superseded_designation_at(bytes, at))?;
        Some(drop_superseded_designations(bytes, first))
    }

    pub(super) fn decode(self, bytes: &[u8]) -> Cow<'_, str> {
        if let Some(bytes) = self.without_superseded_designations(bytes) {
            return Cow::Owned(self.encoding().decode(&bytes).0.into_owned());
        }
        self.encoding().decode(bytes).0
    }

    pub(super) fn decode_checked(self, bytes: &[u8]) -> (Cow<'_, str>, bool) {
        if let Some(bytes) = self.without_superseded_designations(bytes) {
            let (text, _, malformed) = self.encoding().decode(&bytes);
            return (Cow::Owned(text.into_owned()), malformed);
        }
        let (text, _, malformed) = self.encoding().decode(bytes);
        (text, malformed)
    }

    pub(super) fn decode_append(self, bytes: &[u8], out: &mut String) {
        if !matches!(self, MultiByte::Iso2022Jp | MultiByte::Replacement)
            && let (ascii, []) = super::ascii::split_ascii(bytes)
        {
            out.push_str(ascii);
        } else {
            let normalized = self.without_superseded_designations(bytes);
            decode_with(
                self.encoding().new_decoder(),
                normalized.as_deref().unwrap_or(bytes),
                out,
            );
        }
    }

    pub(super) fn decode_prefix(self, bytes: &[u8]) -> Cow<'_, str> {
        if !matches!(self, MultiByte::Iso2022Jp | MultiByte::Replacement)
            && let (ascii, []) = super::ascii::split_ascii(bytes)
        {
            return Cow::Borrowed(ascii);
        }
        let normalized = self.without_superseded_designations(bytes);
        let bytes = normalized.as_deref().unwrap_or(bytes);
        let mut decoder = self.encoding().new_decoder();
        let mut out = String::with_capacity(
            decoder
                .max_utf8_buffer_length(bytes.len())
                .unwrap_or(bytes.len())
                .max(MIN_ROOM),
        );
        let mut rest = bytes;
        loop {
            let (result, read, _) = decoder.decode_to_string(rest, &mut out, false);
            rest = rest.get(read..).unwrap_or_default();
            if result == CoderResult::InputEmpty {
                break;
            }
            out.reserve(
                decoder
                    .max_utf8_buffer_length(rest.len())
                    .unwrap_or(rest.len())
                    .max(MIN_ROOM),
            );
        }
        Cow::Owned(out)
    }
}

#[cfg(feature = "full_encoding")]
fn superseded_designation_at(bytes: &[u8], at: usize) -> bool {
    let is_designation = |bytes: &[u8]| {
        matches!(
            bytes,
            [ESC, b'(', b'B' | b'J' | b'I', ..] | [ESC, b'$', b'@' | b'B', ..]
        )
    };
    bytes
        .get(at..)
        .and_then(|rest| rest.split_at_checked(DESIGNATION_LEN))
        .is_some_and(|(designation, next)| is_designation(designation) && is_designation(next))
}

#[cfg(feature = "full_encoding")]
#[cold]
fn drop_superseded_designations(bytes: &[u8], first: usize) -> Vec<u8> {
    let mut normalized = Vec::with_capacity(bytes.len());
    normalized.extend_from_slice(bytes.get(..first).unwrap_or_default());
    let resume = first + DESIGNATION_LEN;
    let mut copied = resume;
    for at in memchr_iter(ESC, bytes.get(resume..).unwrap_or_default()) {
        let at = resume + at;
        if superseded_designation_at(bytes, at) {
            normalized.extend_from_slice(bytes.get(copied..at).unwrap_or_default());
            copied = at + DESIGNATION_LEN;
        }
    }
    normalized.extend_from_slice(bytes.get(copied..).unwrap_or_default());
    normalized
}

#[cfg(feature = "full_encoding")]
pub(super) fn decode_with(mut decoder: Decoder, mut bytes: &[u8], out: &mut String) {
    loop {
        out.reserve(
            decoder
                .max_utf8_buffer_length(bytes.len())
                .unwrap_or(bytes.len())
                .max(MIN_ROOM),
        );
        let (result, read, _) = decoder.decode_to_string(bytes, out, true);
        bytes = bytes.get(read..).unwrap_or_default();
        if result == CoderResult::InputEmpty {
            break;
        }
    }
}

#[cfg(not(feature = "full_encoding"))]
impl MultiByte {
    pub(super) fn decode_prefix(self, bytes: &[u8]) -> Cow<'_, str> {
        super::utf8::decode(super::utf8::complete_prefix(bytes))
    }

    pub(super) fn decode(self, bytes: &[u8]) -> Cow<'_, str> {
        super::utf8::decode(bytes)
    }

    pub(super) fn decode_checked(self, bytes: &[u8]) -> (Cow<'_, str>, bool) {
        super::utf8::decode_checked(bytes)
    }

    pub(super) fn decode_append(self, bytes: &[u8], out: &mut String) {
        super::utf8::decode_append(bytes, out);
    }
}
