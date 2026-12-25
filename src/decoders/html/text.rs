/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use memchr::memchr;

use super::decode_entity;

const COMMENT_OPEN: &[u8] = b"--";
const COMMENT_CLOSE: &[u8] = b"--";
const COMMENT_BANG_CLOSE: &[u8] = b"--!";
const WORD: usize = 8;
const ONES: u64 = 0x0101_0101_0101_0101;
const HIGHS: u64 = ONES << 7;

static TEXT_DELIMITERS: [bool; 256] = delimiters(b"<&; \t\r\n");
static TAG_DELIMITERS: [bool; 256] = delimiters(b"<>/ \t\r\n");
static ATTRIBUTE_DELIMITERS: [bool; 256] = delimiters(b"<>=");
static MARKUP_START: [bool; 256] =
    delimiters(b"/!?abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ");

const fn delimiters(bytes: &[u8]) -> [bool; 256] {
    let mut table = [false; 256];
    let mut index = 0;
    while index < bytes.len() {
        table[bytes[index] as usize] = true;
        index += 1;
    }
    table
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tag {
    Break,
    Block,
    Cell,
    Head,
    Style,
    Script,
    Template,
    Title,
    Body,
}

impl Tag {
    fn parse(name: &[u8]) -> Option<Tag> {
        hashify::map_ignore_case!(name, Tag,
            "br" => Tag::Break,
            "address" => Tag::Block,
            "article" => Tag::Block,
            "aside" => Tag::Block,
            "blockquote" => Tag::Block,
            "caption" => Tag::Block,
            "center" => Tag::Block,
            "dd" => Tag::Block,
            "details" => Tag::Block,
            "div" => Tag::Block,
            "dl" => Tag::Block,
            "dt" => Tag::Block,
            "fieldset" => Tag::Block,
            "figcaption" => Tag::Block,
            "figure" => Tag::Block,
            "footer" => Tag::Block,
            "form" => Tag::Block,
            "h1" => Tag::Block,
            "h2" => Tag::Block,
            "h3" => Tag::Block,
            "h4" => Tag::Block,
            "h5" => Tag::Block,
            "h6" => Tag::Block,
            "header" => Tag::Block,
            "hr" => Tag::Block,
            "li" => Tag::Block,
            "main" => Tag::Block,
            "nav" => Tag::Block,
            "ol" => Tag::Block,
            "p" => Tag::Block,
            "pre" => Tag::Block,
            "section" => Tag::Block,
            "summary" => Tag::Block,
            "table" => Tag::Block,
            "tr" => Tag::Block,
            "ul" => Tag::Block,
            "td" => Tag::Cell,
            "th" => Tag::Cell,
            "head" => Tag::Head,
            "body" => Tag::Body,
            "title" => Tag::Title,
            "style" => Tag::Style,
            "script" => Tag::Script,
            "template" => Tag::Template,
        )
        .copied()
    }
}

pub(super) fn html_to_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    convert::<false>(input, usize::MAX, &mut out);
    out
}

pub(crate) fn html_to_text_prefix(input: &str, limit: usize, out: &mut String) -> bool {
    convert::<true>(input, limit, out)
}

fn convert<const PREVIEW: bool>(input: &str, limit: usize, out: &mut String) -> bool {
    let bytes = input.as_bytes();
    let mut sink = Sink::<PREVIEW> {
        input,
        bytes,
        limit,
        room: limit.saturating_sub(out.len()),
        out,
        pending_start: 0,
        pending_end: 0,
    };
    let mut hidden = Hidden::default();
    let mut is_after_space = false;
    let mut is_new_line = true;
    let mut pos = 0;

    while let Some((&byte, rest)) = bytes.get(pos..).and_then(<[u8]>::split_first) {
        if byte == b'<' && (Markup::starts(rest) || hidden.is_beyond_head()) {
            let Some(markup) = Markup::parse(bytes, pos + 1) else {
                break;
            };
            pos = markup.end;
            if hidden.is_only_head() && markup.ends_head() {
                hidden = Hidden::default();
            }
            match markup.tag {
                Some(Tag::Head) => {
                    hidden.set(Tag::Head, markup.is_open);
                    hidden.set(Tag::Title, false);
                }
                Some(Tag::Title) => hidden.set(Tag::Title, markup.is_open && hidden.has(Tag::Head)),
                Some(tag @ (Tag::Style | Tag::Script | Tag::Template)) => {
                    hidden.set(tag, markup.is_open)
                }
                Some(_) if hidden.any() => (),
                Some(Tag::Block) if is_new_line => (),
                Some(Tag::Break | Tag::Block) => {
                    if sink.newline() {
                        return true;
                    }
                    is_after_space = false;
                    is_new_line = true;
                }
                Some(Tag::Cell) => is_after_space = true,
                Some(Tag::Body) | None => (),
            }
            if hidden.any() {
                pos = next_markup(bytes, pos);
            }
        } else if matches!(byte, b' ' | b'\t' | b'\r' | b'\n') {
            is_after_space = true;
            pos += 1;
        } else {
            let start = pos;
            let add_space = is_after_space && !is_new_line;
            if byte == b'<' {
                hidden = Hidden::default();
                if rest.is_empty() {
                    sink.text(start, start + 1, add_space);
                    break;
                }
            }
            is_new_line = false;
            let is_full = if byte == b'&' {
                pos += 1 + run_until(rest, 0, &TEXT_DELIMITERS);
                is_after_space = false;
                if bytes.get(pos) == Some(&b';') {
                    pos += 1;
                    sink.entity(start, pos, add_space)
                } else {
                    sink.text(start, pos, add_space) && pos < bytes.len()
                }
            } else {
                let window = sink.window(rest);
                let run = text_run(window);
                pos += 1 + run;
                if PREVIEW && run == window.len() {
                    pos = input.ceil_char_boundary(pos);
                }
                is_after_space = bytes.get(pos - 1) == Some(&b' ');
                let end = pos - usize::from(is_after_space);
                if let Some(b'\r' | b'\n') = bytes.get(pos) {
                    is_after_space = true;
                    pos += 1;
                }
                sink.text(start, end, add_space)
            };
            if is_full {
                return true;
            }
        }
    }
    sink.flush();
    false
}

#[derive(Default, Clone, Copy)]
struct Hidden(u8);

impl Hidden {
    #[inline(always)]
    fn any(self) -> bool {
        self.0 != 0
    }

    fn has(self, tag: Tag) -> bool {
        self.0 & Self::bit(tag) != 0
    }

    fn is_beyond_head(self) -> bool {
        self.0 & !Self::bit(Tag::Head) != 0
    }

    fn is_only_head(self) -> bool {
        self.0 == Self::bit(Tag::Head)
    }

    fn set(&mut self, tag: Tag, is_open: bool) {
        match is_open {
            true => self.0 |= Self::bit(tag),
            false => self.0 &= !Self::bit(tag),
        }
    }

    const fn bit(tag: Tag) -> u8 {
        1 << tag as u8
    }
}

struct Markup {
    tag: Option<Tag>,
    is_open: bool,
    end: usize,
}

impl Markup {
    fn starts(rest: &[u8]) -> bool {
        rest.first()
            .is_some_and(|&byte| MARKUP_START[usize::from(byte)])
    }

    fn ends_head(&self) -> bool {
        self.is_open
            && matches!(
                self.tag,
                Some(Tag::Body | Tag::Break | Tag::Block | Tag::Cell)
            )
    }

    #[inline(always)]
    fn parse(bytes: &[u8], mut pos: usize) -> Option<Markup> {
        'tag: loop {
            let mut markup = Markup {
                tag: None,
                is_open: true,
                end: 0,
            };
            loop {
                match bytes.get(pos)? {
                    b' ' | b'\t' | b'\r' | b'\n' => (),
                    b'/' => markup.is_open = false,
                    b'<' => {
                        pos += 1;
                        continue 'tag;
                    }
                    b'>' => {
                        markup.end = pos + 1;
                        return Some(markup);
                    }
                    b'!' if bytes.get(pos + 1..)?.starts_with(COMMENT_OPEN) => {
                        markup.end = comment_close(bytes, pos + 1)? + 1;
                        return Some(markup);
                    }
                    _ => break,
                }
                pos += 1;
            }
            let start = pos;
            let mut end = pos + 1;
            pos = end;
            loop {
                let run = run_until(bytes, pos, &TAG_DELIMITERS);
                pos += run;
                if run > 0 {
                    end = pos;
                }
                if *bytes.get(pos)? != b'/' {
                    break;
                }
                pos += 1;
            }
            let name = bytes.get(start..end)?;
            while matches!(bytes.get(pos)?, b' ' | b'\t' | b'\r' | b'\n' | b'/') {
                pos += 1;
            }
            if !matches!(bytes.get(pos)?, b'<' | b'>') {
                pos += 1;
            }
            loop {
                pos += run_until(bytes, pos, &ATTRIBUTE_DELIMITERS);
                match bytes.get(pos)? {
                    b'<' => {
                        pos += 1;
                        continue 'tag;
                    }
                    b'>' => {
                        markup.tag = Tag::parse(name);
                        markup.end = pos + 1;
                        return Some(markup);
                    }
                    _ => pos = attribute_value_end(bytes, pos + 1),
                }
            }
        }
    }
}

#[inline(always)]
fn text_run(bytes: &[u8]) -> usize {
    if let Some(b'\t' | b'\r' | b'\n' | b'<' | b'&') = bytes.first() {
        return 0;
    }
    let run = text_run_with::<false>(bytes);
    match bytes.get(run..) {
        Some(rest @ [0..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f, ..]) => {
            run + text_run_with_controls(rest)
        }
        _ => run,
    }
}

#[cold]
#[inline(never)]
fn text_run_with_controls(bytes: &[u8]) -> usize {
    text_run_with::<true>(bytes)
}

#[inline(always)]
fn text_run_with<const CONTROLS: bool>(bytes: &[u8]) -> usize {
    let (words, tail) = bytes.as_chunks::<WORD>();
    let mut done = 0;
    let mut spaced = 0;
    for word in words {
        let word = u64::from_le_bytes(*word);
        let spaces = zero_bytes(word ^ (ONES * u64::from(b' ')));
        let stops = (spaces & ((spaces << 8) | spaced))
            | zero_bytes(word ^ (ONES * u64::from(b'<')))
            | zero_bytes(word ^ (ONES * u64::from(b'&')))
            | match CONTROLS {
                true => {
                    zero_bytes(word ^ (ONES * u64::from(b'\t')))
                        | zero_bytes(word ^ (ONES * u64::from(b'\r')))
                        | zero_bytes(word ^ (ONES * u64::from(b'\n')))
                }
                false => word.wrapping_sub(ONES * u64::from(b' ')) & !word & HIGHS,
            };
        if stops != 0 {
            return done + (stops.trailing_zeros() / u8::BITS) as usize;
        }
        spaced = spaces >> (u64::BITS - u8::BITS);
        done += WORD;
    }
    let mut after_space = spaced != 0;
    done + tail
        .iter()
        .take_while(|&&byte| {
            let is_space = byte == b' ';
            let is_stop = matches!(byte, b'\t' | b'\r' | b'\n' | b'<' | b'&');
            let is_text = !is_stop && !(is_space && after_space);
            after_space = is_space;
            is_text
        })
        .count()
}

#[inline(always)]
fn zero_bytes(word: u64) -> u64 {
    word.wrapping_sub(ONES) & !word & HIGHS
}

#[inline(never)]
fn next_markup(bytes: &[u8], pos: usize) -> usize {
    bytes
        .get(pos..)
        .and_then(|rest| memchr(b'<', rest))
        .map_or(bytes.len(), |offset| pos + offset)
}

fn run_until(bytes: &[u8], pos: usize, delimiters: &[bool; 256]) -> usize {
    let rest = bytes.get(pos..).unwrap_or_default();
    rest.iter()
        .position(|&byte| delimiters[usize::from(byte)])
        .unwrap_or(rest.len())
}

fn attribute_value_end(bytes: &[u8], pos: usize) -> usize {
    let value = bytes.get(pos..).unwrap_or_default().trim_ascii_start();
    let after = match value.split_first() {
        Some((&quote @ (b'"' | b'\''), quoted)) => memchr(quote, quoted)
            .and_then(|close| quoted.get(close + 1..))
            .unwrap_or_default(),
        _ => value,
    };
    bytes.len() - after.len()
}

fn comment_close(bytes: &[u8], comment_start: usize) -> Option<usize> {
    let mut pos = comment_start;
    loop {
        let close = pos + memchr(b'>', bytes.get(pos..)?)?;
        let comment = bytes.get(comment_start..close)?;
        if comment.ends_with(COMMENT_CLOSE)
            || comment
                .strip_prefix(COMMENT_OPEN)
                .is_some_and(|body| body.ends_with(COMMENT_BANG_CLOSE))
        {
            return Some(close);
        }
        pos = close + 1;
    }
}

struct Sink<'x, 'o, const PREVIEW: bool> {
    input: &'x str,
    bytes: &'x [u8],
    out: &'o mut String,
    limit: usize,
    room: usize,
    pending_start: usize,
    pending_end: usize,
}

impl<const PREVIEW: bool> Sink<'_, '_, PREVIEW> {
    #[inline(always)]
    fn window<'r>(&self, rest: &'r [u8]) -> &'r [u8] {
        match PREVIEW {
            true => rest.get(..self.room).unwrap_or(rest),
            false => rest,
        }
    }

    fn len(&self) -> usize {
        self.out.len() + (self.pending_end - self.pending_start)
    }

    fn entity(&mut self, start: usize, end: usize, add_space: bool) -> bool {
        let Some(ch) = self.input.get(start..end).and_then(decode_entity) else {
            return self.text(start, end, add_space);
        };
        self.flush();
        if add_space {
            self.out.push(' ');
        }
        if ch != '\r' || !PREVIEW {
            self.out.push(ch);
        }
        self.limit_reached()
    }

    fn text(&mut self, start: usize, end: usize, add_space: bool) -> bool {
        let span_start = match start.checked_sub(1) {
            Some(space) if add_space && self.bytes.get(space) == Some(&b' ') => space,
            _ if add_space => {
                self.flush();
                self.out.push(' ');
                start
            }
            _ => start,
        };
        if self.pending_start < self.pending_end && self.pending_end == span_start {
            self.pending_end = end;
        } else {
            self.flush();
            self.pending_start = span_start;
            self.pending_end = end;
        }
        self.limit_reached()
    }

    fn newline(&mut self) -> bool {
        self.flush();
        self.out.push('\n');
        self.limit_reached()
    }

    fn limit_reached(&mut self) -> bool {
        if !PREVIEW {
            return false;
        }
        match self.limit.checked_sub(self.len()) {
            Some(room) => {
                self.room = room;
                false
            }
            None => {
                self.flush();
                true
            }
        }
    }

    fn flush(&mut self) {
        if let Some(pending) = self.input.get(self.pending_start..self.pending_end) {
            self.out.push_str(pending);
        }
        self.pending_start = self.pending_end;
    }
}

#[cfg(test)]
mod tests;
