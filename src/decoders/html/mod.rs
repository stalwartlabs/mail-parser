/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

//! HTML to text, text to HTML, and HTML charset declarations.

mod entities;
mod meta;
mod text;

use std::char::REPLACEMENT_CHARACTER;

use memchr::{memchr_iter, memchr2_iter, memchr3_iter};

pub use meta::strip_charset_meta;
pub(crate) use text::html_to_text_prefix;

const BEYOND_UNICODE: u32 = 0x11_0000;
const HTML_PREFIX: &str = "<html><body>";
const HTML_SUFFIX: &str = "</body></html>";
const LINE_BREAK: &str = "<br/>";
const UNCHECKED_DIGITS: usize = 7;
const C1_REFERENCES: [char; 32] = [
    '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}',
    '\u{90}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
];

/// Converts HTML to plain text: tags are removed, entities decoded and
/// white space collapsed; `<br>` becomes a line break, the start and end of
/// a block element (`<p>`, `<div>`, `<li>`, `<tr>`, `<h1>`, ...) end the
/// current line unless it is empty, and table cells are separated by a
/// space; the content of `<head>`, `<style>`, `<script>` and `<template>` is
/// skipped. A `<` that is not followed by a letter, `/`, `!` or `?` starts no
/// tag and is text.
pub fn html_to_text(input: &str) -> String {
    text::html_to_text(input)
}

/// Appends one text token of an HTML document to `result`, decoded when it
/// is an entity (`&amp;`, `&#233;`), after a space when `add_space` is set.
/// Invalid UTF-8 becomes U+FFFD. For callers with their own HTML tokenizer.
pub fn add_html_token(result: &mut String, token: &[u8], add_space: bool) {
    let token = String::from_utf8_lossy(token);
    if add_space {
        result.push(' ');
    }
    match decode_entity(&token) {
        Some(ch) => result.push(ch),
        None => result.push_str(&token),
    }
}

/// Converts plain text to HTML: `<`, `>` and `&` are escaped, line breaks
/// become `<br/>`, carriage returns are dropped, and the result is wrapped
/// in `<html><body>`.
pub fn text_to_html(input: &str) -> String {
    let bytes = input.as_bytes();
    let line_breaks = memchr_iter(b'\n', bytes).count();
    let mut result = String::with_capacity(
        bytes.len() + line_breaks * (LINE_BREAK.len() - 1) + HTML_PREFIX.len() + HTML_SUFFIX.len(),
    );
    result.push_str(HTML_PREFIX);
    let mut common = memchr3_iter(b'\n', b'\r', b'<', bytes);
    let mut rare = memchr2_iter(b'>', b'&', bytes);
    let mut next_common = common.next();
    let mut next_rare = rare.next();
    let mut literal_start = 0;
    while let Some(special) = earliest(next_common, next_rare) {
        result.push_str(input.get(literal_start..special).unwrap_or_default());
        result.push_str(match bytes.get(special) {
            Some(b'\n') => LINE_BREAK,
            Some(b'<') => "&lt;",
            Some(b'>') => "&gt;",
            Some(b'&') => "&amp;",
            _ => "",
        });
        literal_start = special + 1;
        if next_common == Some(special) {
            next_common = common.next();
        }
        if next_rare == Some(special) {
            next_rare = rare.next();
        }
    }
    result.push_str(input.get(literal_start..).unwrap_or_default());
    result.push_str(HTML_SUFFIX);
    result
}

fn earliest(first: Option<usize>, second: Option<usize>) -> Option<usize> {
    match (first, second) {
        (Some(first), Some(second)) => Some(first.min(second)),
        (first, second) => first.or(second),
    }
}

fn numeric_reference(code: u32) -> char {
    code.checked_sub(0x80)
        .and_then(|index| C1_REFERENCES.get(index as usize).copied())
        .or_else(|| char::from_u32(code))
        .filter(|&ch| ch != '\0')
        .unwrap_or(REPLACEMENT_CHARACTER)
}

fn numeric_code<const RADIX: u32>(digits: &str) -> Option<u32> {
    if digits.is_empty() {
        return None;
    }
    let mut code = 0;
    let mut digits = digits.bytes();
    for byte in digits.by_ref().take(UNCHECKED_DIGITS) {
        code = code * RADIX + char::from(byte).to_digit(RADIX)?;
    }
    for byte in digits {
        code = (code * RADIX + char::from(byte).to_digit(RADIX)?).min(BEYOND_UNICODE);
    }
    Some(code)
}

fn decode_entity(token: &str) -> Option<char> {
    let entity = token.strip_prefix('&')?.strip_suffix(';')?;
    let code = match entity.strip_prefix('#') {
        Some(number) => match number.strip_prefix(['x', 'X']) {
            Some(hex) => numeric_code::<16>(hex)?,
            None => numeric_code::<10>(number)?,
        },
        None => entities::lookup(entity.as_bytes()).copied()?,
    };
    Some(numeric_reference(code))
}

#[cfg(test)]
mod tests {
    use super::{
        add_html_token, decode_entity, html_to_text, numeric_reference, strip_charset_meta,
        text_to_html,
    };
    use crate::{Charset, fields::tests::load_text_pairs};
    use std::borrow::Cow;

    #[test]
    fn text_to_html_fixtures() {
        let tests = load_text_pairs("decoders/text_to_html.json");
        assert_eq!(tests.len(), 3);
        for (input, expected) in tests {
            assert_eq!(text_to_html(&input), expected, "{input:?}");
        }
    }

    #[test]
    fn html_to_text_fixtures() {
        let tests = load_text_pairs("decoders/html_to_text.json");
        assert_eq!(tests.len(), 41);
        for (input, expected) in tests {
            assert_eq!(html_to_text(&input), expected, "{input:?}");
        }
    }

    #[test]
    fn html_entity_fixtures() {
        let tests = load_text_pairs("decoders/html_entities.json");
        assert_eq!(tests.len(), 9);
        for (input, expected) in tests {
            let mut result = String::with_capacity(input.len());
            add_html_token(&mut result, input.as_bytes(), false);
            assert_eq!(result, expected, "{input:?}");
        }
    }

    #[test]
    fn numeric_references_follow_the_html_standard() {
        for (input, expected) in [
            ("it&#146;s", "it\u{2019}s"),
            ("&#128;&#x80;&#159;", "\u{20ac}\u{20ac}\u{178}"),
            ("&#129;&#160;", "\u{81}\u{a0}"),
            ("&#0;&#x0;", "\u{fffd}\u{fffd}"),
            ("&#xD800;&#x110000;", "\u{fffd}\u{fffd}"),
        ] {
            assert_eq!(html_to_text(input), expected, "{input:?}");
        }
        for byte in 0x80..=0x9f {
            let decoded = Charset::Windows1252.decode(&[byte]).into_owned();
            let expected = match decoded.as_str() {
                "\u{fffd}" => char::from(byte).to_string(),
                _ => decoded,
            };
            let mut result = String::new();
            add_html_token(&mut result, format!("&#{byte};").as_bytes(), false);
            assert_eq!(result, expected, "{byte}");
        }
    }

    #[test]
    fn out_of_range_numeric_references_are_replaced() {
        for (input, expected) in [
            ("&#4294967296;", "\u{fffd}"),
            ("&#99999999999999999999999;", "\u{fffd}"),
            ("&#x100000000;", "\u{fffd}"),
            ("&#xFFFFFFFFFFFFFFFFFFFF;", "\u{fffd}"),
        ] {
            assert_eq!(html_to_text(input), expected, "{input:?}");
            let mut result = String::new();
            add_html_token(&mut result, input.as_bytes(), false);
            assert_eq!(result, expected, "{input:?}");
        }
    }

    #[test]
    fn signed_numeric_references_are_not_decoded() {
        for input in ["&#+65;", "&#x+41;", "&#x;", "&#;", "&#-1;"] {
            let mut result = String::new();
            add_html_token(&mut result, input.as_bytes(), false);
            assert_eq!(result, input, "{input:?}");
        }
    }

    // Numeric references of every length agree with a saturating digit-by-digit fold
    #[test]
    fn numeric_codes_match_reference() {
        const DIGITS: &[u8] = b"0000123456789abcdefABCDEFg+- ";
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound as u64) as usize
        };
        for round in 0..400_000 {
            let (radix, prefix, pool) = match round % 4 {
                0 => (10, "&#", 13),
                1 => (16, "&#x", 25),
                2 => (10, "&#", DIGITS.len()),
                _ => (16, "&#X", DIGITS.len()),
            };
            let digits: String = (0..next(14))
                .filter_map(|_| DIGITS.get(next(pool)).copied().map(char::from))
                .collect();
            let expected = digits
                .chars()
                .try_fold(0u32, |code, ch| {
                    let digit = ch.to_digit(radix)?;
                    Some(code.saturating_mul(radix).saturating_add(digit))
                })
                .filter(|_| !digits.is_empty())
                .map(numeric_reference);
            let token = format!("{prefix}{digits};");
            assert_eq!(decode_entity(&token), expected, "{token:?}");
        }
    }

    #[test]
    fn charset_meta_fixtures() {
        let tests = load_text_pairs("decoders/charset_meta.json");
        assert_eq!(tests.len(), 7);
        for (input, expected) in tests {
            let stripped = strip_charset_meta(&input);
            assert_eq!(
                matches!(stripped, Cow::Borrowed(_)),
                input == expected,
                "{input:?}"
            );
            assert_eq!(stripped, expected, "{input:?}");
        }
    }
}
