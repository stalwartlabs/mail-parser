/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use super::{FieldCtx, GroupMark, push_utf8_lossy};
use crate::{
    decoders::charsets::{self, Charset},
    scan::{ByteSet, Kernel},
    store::{Str, Value},
};
use encodify::rfc2047::EncodedWord;
use std::{mem, ops::Range};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum State {
    Name = 1,
    Address = 2,
    Quote = 4,
    Comment = 8,
}

const IN_NAME: u8 = State::Name as u8;
const IN_ADDRESS: u8 = State::Address as u8;
const IN_QUOTE: u8 = State::Quote as u8;
const IN_COMMENT: u8 = State::Comment as u8;
const EVERYWHERE: u8 = IN_NAME | IN_ADDRESS | IN_QUOTE | IN_COMMENT;

static STOPS: [u8; 256] = {
    let mut table = [0; 256];
    let mut control = 0;
    while control < 0x20 {
        table[control] = EVERYWHERE;
        control += 1;
    }
    table[0x7f] = EVERYWHERE;
    table[b'\n' as usize] = EVERYWHERE;
    table[b'\r' as usize] = EVERYWHERE;
    table[b' ' as usize] = EVERYWHERE;
    table[b'\t' as usize] = EVERYWHERE;
    table[b'=' as usize] = EVERYWHERE;
    table[b'"' as usize] = IN_NAME | IN_ADDRESS | IN_QUOTE;
    table[b'(' as usize] = IN_NAME | IN_ADDRESS | IN_COMMENT;
    table[b'\\' as usize] = EVERYWHERE;
    table[b',' as usize] = IN_NAME;
    table[b'<' as usize] = IN_NAME;
    table[b'@' as usize] = IN_NAME;
    table[b':' as usize] = IN_NAME;
    table[b';' as usize] = IN_NAME;
    table[b'>' as usize] = IN_ADDRESS;
    table[b')' as usize] = IN_COMMENT;
    table
};

static SIMPLE_NAME: ByteSet = ByteSet::with_marks(b"\n\r,;<\"(:=\\", b"@");
static SIMPLE_QUOTED: ByteSet = ByteSet::new(b"\n\r\"\\=");
static SIMPLE_ADDRESS: ByteSet = ByteSet::new(b"\n\r>\\(=");
static QUOTED_LOCAL_PART: ByteSet = ByteSet::new(b"\n\"\\");

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn skip_space(bytes: &[u8], mut at: usize) -> usize {
    loop {
        match bytes.get(at) {
            Some(b' ' | b'\t' | b'\r') => at += 1,
            Some(b'\n') if bytes.get(at + 1).copied().is_some_and(is_blank) => at += 2,
            _ => return at,
        }
    }
}

fn skip_blanks_and_folds(bytes: &[u8], mut at: usize) -> usize {
    loop {
        at += match bytes.get(at..) {
            Some([b' ' | b'\t', ..]) => 1,
            Some([b'\n', b' ' | b'\t', ..]) => 2,
            Some([b'\r', b'\n', b' ' | b'\t', ..]) => 3,
            _ => return at,
        };
    }
}

fn is_control(byte: u8) -> bool {
    (byte < 0x20 && byte != b'\t') || byte == 0x7f
}

const LANES: u64 = u64::from_le_bytes([0x01; 8]);
const LANE_HIGH_BITS: u64 = u64::from_le_bytes([0x80; 8]);
const SPACES: u64 = u64::from_le_bytes([b' '; 8]);
const DELETES: u64 = u64::from_le_bytes([0x7f; 8]);

fn word_has_control_or_tab(word: &[u8; 8]) -> bool {
    let word = u64::from_le_bytes(*word);
    let deletes = word ^ DELETES;
    let below_space = word.wrapping_sub(SPACES) & !word;
    let delete = deletes.wrapping_sub(LANES) & !deletes;
    (below_space | delete) & LANE_HIGH_BITS != 0
}

fn has_control_or_tab(bytes: &[u8]) -> bool {
    if let Some(last) = bytes.last_chunk::<8>() {
        let (words, _) = bytes.as_chunks::<8>();
        return words.iter().any(word_has_control_or_tab) || word_has_control_or_tab(last);
    }
    match (bytes.first_chunk::<4>(), bytes.last_chunk::<4>()) {
        (Some(&[a, b, c, d]), Some(&[e, f, g, h])) => {
            word_has_control_or_tab(&[a, b, c, d, e, f, g, h])
        }
        _ => bytes.iter().any(|&byte| byte < b' ' || byte == 0x7f),
    }
}

fn ends_name_atom(byte: u8) -> bool {
    byte != b'=' && STOPS[usize::from(byte)] & IN_NAME != 0
}

fn trimmed_len(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .rposition(|&byte| !is_blank(byte))
        .map_or(0, |last| last + 1)
}

type SimpleShape = (Option<Range<usize>>, Option<Range<usize>>, usize);

#[derive(Clone, Copy)]
struct Item<'x> {
    kernel: Kernel,
    src: &'x [u8],
    start: usize,
    end: usize,
}

impl Item<'_> {
    fn bytes(&self) -> &[u8] {
        self.src.get(self.start..self.end).unwrap_or_default()
    }

    fn find(&self, set: &ByteSet, from: usize) -> Option<usize> {
        self.kernel
            .first_in_set(set, self.src, self.start + from, self.end)
            .map(|pos| pos - self.start)
    }

    #[inline(always)]
    fn shape(&self) -> Option<SimpleShape> {
        let bytes = self.bytes();
        let first = skip_space(bytes, 0);
        let rest = bytes.get(first..)?;
        if rest.first() == Some(&b'"') {
            let close = self.find(&SIMPLE_QUOTED, first + 1)?;
            if close == first + 1 || bytes.get(close) != Some(&b'"') {
                return None;
            }
            let open = skip_space(bytes, close + 1);
            if bytes.get(open) != Some(&b'<') {
                return None;
            }
            let (address, after) = self.angle(open + 1)?;
            return Some((Some(first + 1..close), Some(address), after));
        }
        let found = self
            .kernel
            .stop_in_set(&SIMPLE_NAME, self.src, self.start + first, self.end);
        let stop = found.at.map_or(bytes.len(), |pos| pos - self.start);
        let run = bytes.get(first..stop)?;
        let name_len = trimmed_len(run);
        let name = first..first + name_len;
        match bytes.get(stop) {
            Some(b'<') => {
                let (address, after) = self.angle(stop + 1)?;
                Some(((name_len > 0).then_some(name), Some(address), after))
            }
            None | Some(b',' | b';' | b'\r' | b'\n') if name_len > 0 => {
                if found.marked {
                    Some((None, Some(name), first + name_len))
                } else {
                    Some((Some(name), None, first + name_len))
                }
            }
            _ => None,
        }
    }

    fn angle(&self, open: usize) -> Option<(Range<usize>, usize)> {
        let close = self.angle_end(open)?;
        let content = self.bytes().get(open..close)?;
        let lead = content.iter().position(|&byte| !is_blank(byte))?;
        Some((open + lead..open + trimmed_len(content), close + 1))
    }

    fn angle_end(&self, open: usize) -> Option<usize> {
        let bytes = self.bytes();
        let mut from = open;
        loop {
            let stop = self.find(&SIMPLE_ADDRESS, from)?;
            match bytes.get(stop) {
                Some(b'>') => return Some(stop),
                Some(b'=')
                    if stop > open
                        && stop
                            .checked_sub(1)
                            .and_then(|previous| bytes.get(previous))
                            .is_some_and(|&previous| !is_blank(previous)) =>
                {
                    from = stop + 1
                }
                _ => return None,
            }
        }
    }

    fn quoted_local_part_end(&self) -> Option<usize> {
        let bytes = self.bytes();
        let mut from = 1;
        loop {
            let stop = self.find(&QUOTED_LOCAL_PART, from)?;
            match bytes.get(stop..)? {
                [b'"', b'@', ..] => return Some(stop),
                [b'\\', escaped, ..] if *escaped != b'\n' => from = stop + 2,
                _ => return None,
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MailTail {
    Closed,
    Atom,
    Separator,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum List {
    Name,
    Mail,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Origin {
    Source,
    Decoded,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Piece {
    origin: Origin,
    start: usize,
    end: usize,
    space: bool,
}

const RECORD_LEN: usize = 16;
const TAG_SHIFT: u32 = 56;
const START_MASK: u128 = (1 << TAG_SHIFT) - 1;
const LIST_MASK: u128 = 0b11;
const DECODED_FLAG: u128 = 0b100;
const SPACE_FLAG: u128 = 0b1000;
const END_SHIFT: u32 = 64;

impl Piece {
    const EMPTY: Piece = Piece {
        origin: Origin::Source,
        start: 0,
        end: 0,
        space: false,
    };

    fn record(self, list: List) -> [u8; RECORD_LEN] {
        let mut tag = list as u128;
        if self.origin == Origin::Decoded {
            tag |= DECODED_FLAG;
        }
        if self.space {
            tag |= SPACE_FLAG;
        }
        let start = self.start as u128 & START_MASK;
        let end = (self.end as u128) << END_SHIFT;
        (start | (tag << TAG_SHIFT) | end).to_le_bytes()
    }

    fn from_record(record: &[u8; RECORD_LEN]) -> (u128, Piece) {
        let value = u128::from_le_bytes(*record);
        let tag = value >> TAG_SHIFT;
        (
            tag & LIST_MASK,
            Piece {
                origin: if tag & DECODED_FLAG != 0 {
                    Origin::Decoded
                } else {
                    Origin::Source
                },
                start: (value & START_MASK) as usize,
                end: (value >> END_SHIFT) as usize,
                space: tag & SPACE_FLAG != 0,
            },
        )
    }
}

enum PieceText<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
}

#[derive(Clone, Copy, Debug)]
struct Acc {
    count: usize,
    first: Piece,
}

impl Acc {
    const EMPTY: Acc = Acc {
        count: 0,
        first: Piece::EMPTY,
    };
}

#[derive(Clone, Copy, Debug)]
struct PendingWord<'x> {
    list: List,
    space: bool,
    charset: &'x [u8],
}

#[derive(Clone, Copy, Debug)]
struct OpenGroup {
    empty_name: Option<Str>,
    name: Option<Str>,
    marker: Option<GroupMark>,
}

struct Parser<'x> {
    src: &'x [u8],
    end: usize,
    state: State,
    outer: State,
    depth: usize,
    token: Option<(usize, usize)>,
    email: bool,
    mail_tail: MailTail,
    control_at: Option<usize>,
    mail_invalid: bool,
    token_start: bool,
    escaped: bool,
    address_quoted: bool,
    glued: bool,
    last_encoded: bool,
    literal_until: usize,
    angle_at: usize,
    name: Acc,
    mail: Acc,
    comment: Acc,
    records: usize,
    raw: Vec<u8>,
    text: String,
    pending: Option<PendingWord<'x>>,
    group: Option<OpenGroup>,
}

impl FieldCtx<'_> {
    pub(crate) fn parse_address(&mut self, value: Range<usize>) -> Value {
        let mark = self.address_mark();
        let src = self.src();
        let end = value.end.min(src.len());
        let mut pos = value.start;
        loop {
            let Some(mailbox) = simple_mailbox(self, pos, end) else {
                self.parse_items(pos, end);
                break;
            };
            self.push_mailbox(mailbox.name, mailbox.address);
            match src.get(mailbox.end..end).and_then(<[u8]>::first) {
                Some(b',' | b';') => pos = mailbox.end + 1,
                _ => break,
            }
        }
        self.address_list(mark)
    }

    #[inline(never)]
    fn parse_items(&mut self, start: usize, end: usize) {
        let mut parser = Parser {
            src: self.src(),
            end,
            state: State::Name,
            outer: State::Name,
            depth: 0,
            token: None,
            email: false,
            mail_tail: MailTail::Closed,
            control_at: None,
            mail_invalid: false,
            token_start: true,
            escaped: false,
            address_quoted: false,
            glued: false,
            last_encoded: true,
            literal_until: start,
            angle_at: start,
            name: Acc::EMPTY,
            mail: Acc::EMPTY,
            comment: Acc::EMPTY,
            records: 0,
            raw: self.take_bytes_scratch(),
            text: self.take_text_scratch(),
            pending: None,
            group: None,
        };
        parser.run(self, start);
        parser.add_token();
        parser.add_address(self);
        parser.close_group(self);
        self.put_bytes_scratch(parser.raw);
        self.put_text_scratch(parser.text);
    }
}

struct SimpleMailbox {
    name: Option<Str>,
    address: Option<Str>,
    end: usize,
}

#[inline(always)]
fn simple_mailbox(ctx: &mut FieldCtx<'_>, start: usize, end: usize) -> Option<SimpleMailbox> {
    let item = Item {
        kernel: ctx.kernel(),
        src: ctx.src(),
        start,
        end,
    };
    let bytes = item.bytes();
    let (name, address, after) = item.shape()?;
    let delimiter = skip_space(bytes, after);
    if !matches!(bytes.get(delimiter), None | Some(b',' | b';' | b'\n'))
        || address
            .as_ref()
            .and_then(|range| bytes.get(range.clone()))
            .is_some_and(has_control_or_tab)
    {
        return None;
    }
    let name = name.map(|range| ctx.borrow(start + range.start..start + range.end));
    let address = address.map(|range| ctx.borrow(start + range.start..start + range.end));
    Some(SimpleMailbox {
        name,
        address,
        end: start + delimiter,
    })
}

impl<'x> Parser<'x> {
    fn run(&mut self, ctx: &mut FieldCtx<'_>, start: usize) {
        let src = self.src;
        let mut pos = start;
        let mut item_start = false;
        loop {
            if item_start {
                item_start = false;
                if !self.escaped
                    && let Some(next) = self.simple_item(ctx, pos)
                {
                    pos = next;
                }
            }
            let rest = src.get(pos..self.end).unwrap_or_default();
            let mask = self.state as u8;
            let Some(run) = rest
                .iter()
                .position(|&byte| STOPS[usize::from(byte)] & mask != 0)
            else {
                if !rest.is_empty() {
                    self.extend(pos, self.end);
                }
                return;
            };
            if run > 0 {
                self.extend(pos, pos + run);
                pos += run;
            }
            let Some((&byte, after)) = rest.get(run..).and_then(<[u8]>::split_first) else {
                return;
            };
            match byte {
                b'\n' => {
                    self.add_token();
                    if !matches!(after.first(), Some(b' ' | b'\t')) {
                        return;
                    }
                    if self.state == State::Quote {
                        pos += 1;
                    } else {
                        self.token_start = true;
                        pos += 2;
                    }
                }
                b' ' | b'\t' => {
                    let blanks = 1 + after.iter().take_while(|&&byte| is_blank(byte)).count();
                    self.token_start = true;
                    self.glued &= !self.escaped;
                    self.escaped = false;
                    if self.state == State::Quote {
                        let first = self.token.map_or(pos, |(first, _)| first);
                        self.token = Some((first, pos + blanks));
                    }
                    pos += blanks;
                }
                b'\r' => {
                    if self.token.is_some()
                        && self.control_at.is_none()
                        && after.first() != Some(&b'\n')
                    {
                        self.control_at = Some(pos);
                    }
                    pos += 1;
                }
                b'\\' if !self.escaped && self.address_quoted && self.state == State::Address => {
                    self.extend(pos, pos + 1);
                    self.escaped = true;
                    pos += 1;
                }
                b'\\' if !self.escaped => {
                    let glued = !self.token_start;
                    if let Some((first, _)) = self.token {
                        if self.state == State::Quote {
                            self.token = Some((first, pos));
                        }
                        self.add_token();
                    }
                    self.escaped = true;
                    self.glued = glued;
                    pos += 1;
                }
                b'=' if self.token_start && !self.escaped && after.first() == Some(&b'?') => {
                    match self.encoded_word(pos) {
                        Some(consumed) => pos += consumed,
                        None => {
                            self.extend(pos, pos + 1);
                            pos += 1;
                        }
                    }
                }
                b'=' if !self.escaped
                    && after.first() == Some(&b'?')
                    && self.ends_token_at_glued_word(pos) => {}
                b',' => {
                    self.add_token();
                    self.add_address(ctx);
                    pos += 1;
                    item_start = true;
                }
                b'<' => {
                    self.email = false;
                    self.add_token();
                    self.state = State::Address;
                    pos += 1;
                }
                b'>' => {
                    self.address_quoted = false;
                    self.add_token();
                    self.state = State::Name;
                    self.mail_tail = MailTail::Closed;
                    pos += 1;
                }
                b'"' if !self.escaped && self.state == State::Name => {
                    let quoted = Item {
                        kernel: ctx.kernel(),
                        src,
                        start: pos,
                        end: self.end,
                    };
                    match quoted.quoted_local_part_end() {
                        Some(close) => {
                            if self.control_at.is_none()
                                && src
                                    .get(pos..pos + close + 1)
                                    .is_some_and(|local| local.iter().copied().any(is_control))
                            {
                                self.control_at = Some(pos);
                            }
                            self.extend(pos, pos + close + 1);
                            pos += close + 1;
                        }
                        None => {
                            self.state = State::Quote;
                            self.add_token();
                            pos += 1;
                        }
                    }
                }
                b'"' if !self.escaped && self.state == State::Address => {
                    self.address_quoted = !self.address_quoted;
                    self.extend(pos, pos + 1);
                    pos += 1;
                }
                b'"' if !self.escaped => {
                    self.add_token();
                    self.state = State::Name;
                    pos += 1;
                }
                b'@' => {
                    self.email = true;
                    self.extend(pos, pos + 1);
                    pos += 1;
                }
                b'(' if !self.escaped && self.state == State::Comment => {
                    self.depth += 1;
                    self.extend(pos, pos + 1);
                    pos += 1;
                }
                b'(' if !self.escaped => {
                    self.add_token();
                    self.outer = self.state;
                    self.state = State::Comment;
                    self.depth = 1;
                    self.last_encoded = false;
                    pos += 1;
                }
                b')' if !self.escaped && self.depth > 1 => {
                    self.depth -= 1;
                    self.extend(pos, pos + 1);
                    pos += 1;
                }
                b')' if !self.escaped => {
                    self.add_token();
                    self.depth = 0;
                    self.state = self.outer;
                    self.last_encoded = false;
                    pos += 1;
                }
                b':' if !self.escaped => {
                    self.close_group(ctx);
                    self.add_token();
                    self.open_group(ctx);
                    pos += 1;
                    item_start = true;
                }
                b';' => {
                    self.add_token();
                    self.add_address(ctx);
                    self.close_group(ctx);
                    pos += 1;
                    item_start = true;
                }
                _ => {
                    if is_control(byte) && self.control_at.is_none() {
                        self.control_at = Some(pos);
                    }
                    self.extend(pos, pos + 1);
                    pos += 1;
                }
            }
        }
    }

    fn extend(&mut self, start: usize, end: usize) {
        self.escaped = false;
        self.token_start = false;
        self.token = Some((self.token.map_or(start, |(first, _)| first), end));
    }

    fn acc(&self, list: List) -> &Acc {
        match list {
            List::Name => &self.name,
            List::Mail => &self.mail,
            List::Comment => &self.comment,
        }
    }

    fn acc_mut(&mut self, list: List) -> &mut Acc {
        match list {
            List::Name => &mut self.name,
            List::Mail => &mut self.mail,
            List::Comment => &mut self.comment,
        }
    }

    fn add_piece(&mut self, list: List, piece: Piece) {
        if self.acc(list).count == 0 {
            self.acc_mut(list).first = piece;
        } else {
            let at = self.records.min(self.raw.len());
            self.raw.splice(at..at, piece.record(list));
            self.records = at + RECORD_LEN;
        }
        self.acc_mut(list).count += 1;
    }

    fn add_token(&mut self) {
        if let Some((start, end)) = self.token.take() {
            self.push_token(start, end);
        }
    }

    #[inline(never)]
    fn push_token(&mut self, start: usize, end: usize) {
        let control = self.control_at.take().is_some_and(|at| at < end);
        let continues_mail = match self.mail_tail {
            MailTail::Closed => false,
            MailTail::Atom => self.src.get(start) == Some(&b'.'),
            MailTail::Separator => true,
        };
        let (list, separated) = match self.state {
            State::Name if !self.email && !continues_mail => (List::Name, true),
            State::Name | State::Address => (List::Mail, false),
            State::Quote => (List::Name, false),
            State::Comment => (List::Comment, true),
        };
        self.flush_word(self.raw.len());
        let space = separated && !mem::take(&mut self.glued) && self.acc(list).count > 0;
        self.mail_invalid |= control && list == List::Mail;
        if self.state != State::Comment {
            self.mail_tail = match list {
                List::Mail if matches!(self.src.get(end.wrapping_sub(1)), Some(b'@' | b'.')) => {
                    MailTail::Separator
                }
                List::Mail => MailTail::Atom,
                List::Name | List::Comment => MailTail::Closed,
            };
        }
        self.add_piece(
            list,
            Piece {
                origin: Origin::Source,
                start,
                end,
                space,
            },
        );
        self.email = false;
        self.token_start = true;
        self.escaped = false;
        self.last_encoded = false;
    }

    #[inline(never)]
    fn ends_token_at_glued_word(&mut self, at: usize) -> bool {
        if at < self.literal_until || self.state != State::Name || self.email || self.mail.count > 0
        {
            return false;
        }
        let atom_end = self.name_atom_end(at);
        if !self.all_decodable_words(at, atom_end) {
            self.literal_until = atom_end;
            return false;
        }
        if atom_end > self.angle_at {
            match self.angle_after_name(atom_end) {
                Ok(angle) => self.angle_at = angle,
                Err(stop) => {
                    self.literal_until = stop;
                    return false;
                }
            }
        }
        self.add_token();
        self.token_start = true;
        self.last_encoded = true;
        true
    }

    fn name_atom_end(&self, from: usize) -> usize {
        self.src
            .get(from..self.end)
            .and_then(|rest| rest.iter().position(|&byte| ends_name_atom(byte)))
            .map_or(self.end, |len| from + len)
    }

    fn all_decodable_words(&mut self, start: usize, end: usize) -> bool {
        let len = self.raw.len();
        let mut rest = self.src.get(start..end).unwrap_or_default();
        while let Some((word, consumed)) = EncodedWord::parse(rest) {
            if !Charset::from_label(word.charset).is_some_and(Charset::is_supported)
                || word.decode_append(&mut self.raw).is_err()
            {
                break;
            }
            rest = rest.get(consumed..).unwrap_or_default();
        }
        self.raw.truncate(len);
        rest.is_empty()
    }

    fn angle_after_name(&self, from: usize) -> Result<usize, usize> {
        let bytes = self.src.get(..self.end).unwrap_or_default();
        let mut at = from;
        loop {
            at = skip_blanks_and_folds(bytes, at);
            match bytes.get(at) {
                Some(b'<') => {
                    let has_address =
                        bytes
                            .get(skip_blanks_and_folds(bytes, at + 1))
                            .is_some_and(|&byte| {
                                !matches!(byte, b'>' | b'(' | b'=' | b'\\') && !is_control(byte)
                            });
                    return if has_address { Ok(at) } else { Err(at) };
                }
                Some(&byte) if !ends_name_atom(byte) => (),
                _ => return Err(at),
            }
            let atom_end = self.name_atom_end(at);
            while let Some(atom) = bytes.get(at..atom_end)
                && atom.starts_with(b"=?")
            {
                match EncodedWord::parse(atom) {
                    Some((_, consumed)) => at += consumed,
                    None => return Err(at),
                }
            }
            at = atom_end;
        }
    }

    fn encoded_word(&mut self, at: usize) -> Option<usize> {
        let (word, consumed) = EncodedWord::parse(self.src.get(at..self.end)?)?;
        let list = match self.state {
            State::Comment => List::Comment,
            _ => List::Name,
        };
        let joinable = self.token.is_none()
            && self.last_encoded
            && self.pending.is_some_and(|pending| {
                pending.list == list && pending.charset.eq_ignore_ascii_case(word.charset)
            });
        let split = self.raw.len();
        word.decode_append(&mut self.raw).ok()?;
        if !joinable {
            self.flush_word(split);
            self.add_token();
            let space =
                !self.last_encoded && self.state != State::Quote && self.acc(list).count > 0;
            self.pending = Some(PendingWord {
                list,
                space,
                charset: word.charset,
            });
        }
        self.last_encoded = true;
        Some(consumed)
    }

    fn flush_word(&mut self, split: usize) {
        let Some(word) = self.pending.take() else {
            return;
        };
        let from = self.records.min(self.raw.len());
        let split = split.clamp(from, self.raw.len());
        let start = self.text.len();
        charsets::decode_append(
            word.charset,
            self.raw.get(from..split).unwrap_or_default(),
            &mut self.text,
        );
        let end = self.text.len();
        self.raw.drain(from..split);
        self.add_piece(
            word.list,
            Piece {
                origin: Origin::Decoded,
                start,
                end,
                space: word.space,
            },
        );
    }

    fn pieces(&self, list: List) -> impl Iterator<Item = Piece> {
        let acc = self.acc(list);
        let records: &[u8] = match acc.count {
            0 | 1 => &[],
            _ => self.raw.get(..self.records).unwrap_or_default(),
        };
        let (records, _) = records.as_chunks::<RECORD_LEN>();
        (acc.count > 0).then_some(acc.first).into_iter().chain(
            records
                .iter()
                .map(Piece::from_record)
                .filter_map(move |(id, piece)| (id == list as u128).then_some(piece)),
        )
    }

    fn piece_text(&self, piece: Piece) -> PieceText<'_> {
        match piece.origin {
            Origin::Source => {
                PieceText::Bytes(self.src.get(piece.start..piece.end).unwrap_or_default())
            }
            Origin::Decoded => {
                PieceText::Text(self.text.get(piece.start..piece.end).unwrap_or_default())
            }
        }
    }

    fn write_list(&self, out: &mut String, list: List) {
        for piece in self.pieces(list) {
            if piece.space {
                out.push(' ');
            }
            match self.piece_text(piece) {
                PieceText::Text(text) => out.push_str(text),
                PieceText::Bytes(bytes) => push_utf8_lossy(out, bytes),
            }
        }
    }

    fn has_whitespace(&self, list: List) -> bool {
        self.pieces(list).any(|piece| {
            piece.space
                || match self.piece_text(piece) {
                    PieceText::Text(text) => text.chars().any(char::is_whitespace),
                    PieceText::Bytes(bytes) => bytes
                        .utf8_chunks()
                        .any(|chunk| chunk.valid().chars().any(char::is_whitespace)),
                }
        })
    }

    fn list_str(&self, ctx: &mut FieldCtx<'_>, list: List) -> Option<Str> {
        let acc = self.acc(list);
        match acc.count {
            0 => None,
            1 => Some(match self.piece_text(acc.first) {
                PieceText::Text(text) => ctx.push_str(text),
                PieceText::Bytes(_) => ctx.borrow(acc.first.start..acc.first.end),
            }),
            _ => Some(ctx.push_with(|pool| self.write_list(pool, list))),
        }
    }

    fn with_comment(&self, ctx: &mut FieldCtx<'_>, write: impl Fn(&Self, &mut String)) -> Str {
        ctx.push_with(|pool| {
            write(self, pool);
            pool.push_str(" (");
            self.write_list(pool, List::Comment);
            pool.push(')');
        })
    }

    fn reset_lists(&mut self) {
        self.name = Acc::EMPTY;
        self.mail = Acc::EMPTY;
        self.comment = Acc::EMPTY;
        self.records = 0;
        self.mail_tail = MailTail::Closed;
        self.mail_invalid = false;
        self.raw.clear();
        self.text.clear();
    }

    fn add_address(&mut self, ctx: &mut FieldCtx<'_>) {
        self.flush_word(self.raw.len());
        if self.mail_invalid {
            self.reset_lists();
            self.push_member(ctx, None, None);
            return;
        }
        let name_only = |parser: &Self, pool: &mut String| parser.write_list(pool, List::Name);
        let (name, address) = match (
            self.mail.count > 0,
            self.name.count > 0,
            self.comment.count > 0,
        ) {
            (true, true, true) => (
                Some(self.with_comment(ctx, name_only)),
                self.list_str(ctx, List::Mail),
            ),
            (true, true, false) => (
                self.list_str(ctx, List::Name),
                self.list_str(ctx, List::Mail),
            ),
            (true, false, true) => (
                self.list_str(ctx, List::Comment),
                self.list_str(ctx, List::Mail),
            ),
            (true, false, false) => (None, self.list_str(ctx, List::Mail)),
            (false, true, true) if self.has_whitespace(List::Name) => {
                (Some(self.with_comment(ctx, name_only)), None)
            }
            (false, true, true) => (
                self.list_str(ctx, List::Comment),
                self.list_str(ctx, List::Name),
            ),
            (false, true, false) => (self.list_str(ctx, List::Name), None),
            (false, false, true) => (self.list_str(ctx, List::Comment), None),
            (false, false, false) => return,
        };
        self.reset_lists();
        self.push_member(ctx, name, address);
    }

    fn push_member(&mut self, ctx: &mut FieldCtx<'_>, name: Option<Str>, address: Option<Str>) {
        if let Some(group) = self.group.as_mut()
            && group.marker.is_none()
        {
            group.marker = Some(ctx.push_group(group.name));
        }
        ctx.push_mailbox(name, address);
    }

    fn simple_item(&mut self, ctx: &mut FieldCtx<'_>, start: usize) -> Option<usize> {
        let mailbox = simple_mailbox(ctx, start, self.end)?;
        self.push_member(ctx, mailbox.name, mailbox.address);
        self.last_encoded = false;
        Some(mailbox.end)
    }

    fn write_group_name(&self, out: &mut String) {
        self.write_list(out, List::Name);
        if self.name.count > 0 && self.mail.count > 0 {
            out.push(' ');
        }
        self.write_list(out, List::Mail);
    }

    fn open_group(&mut self, ctx: &mut FieldCtx<'_>) {
        self.flush_word(self.raw.len());
        let empty_name = match (self.name.count > 0, self.mail.count > 0) {
            (true, true) => Some(ctx.push_with(|pool| self.write_group_name(pool))),
            (true, false) => self.list_str(ctx, List::Name),
            (false, true) => self.list_str(ctx, List::Mail),
            (false, false) => None,
        };
        let name = match (empty_name, self.comment.count > 0) {
            (Some(_), true) => Some(self.with_comment(ctx, Self::write_group_name)),
            (Some(name), false) => Some(name),
            (None, true) => self.list_str(ctx, List::Comment),
            (None, false) => None,
        };
        self.reset_lists();
        self.group = Some(OpenGroup {
            empty_name,
            name,
            marker: None,
        });
    }

    fn close_group(&mut self, ctx: &mut FieldCtx<'_>) {
        match self.group.take() {
            Some(OpenGroup {
                marker: Some(marker),
                ..
            }) => ctx.end_group(marker),
            Some(OpenGroup {
                empty_name: Some(name),
                ..
            }) => {
                let marker = ctx.push_group(Some(name));
                ctx.end_group(marker);
            }
            _ => (),
        }
    }
}

/// The local part of an address (before the first `@`), when it is ASCII
/// and both sides of the `@` are non-empty.
pub fn parse_address_local_part(addr: &str) -> Option<&str> {
    let (local, domain) = addr.split_once('@')?;
    (!local.is_empty() && local.is_ascii() && !domain.is_empty()).then_some(local)
}

/// The domain of an address (after the first `@`), when the local part is
/// ASCII and both sides of the `@` are non-empty.
pub fn parse_address_domain(addr: &str) -> Option<&str> {
    let (local, domain) = addr.split_once('@')?;
    (!local.is_empty() && local.is_ascii() && !domain.is_empty()).then_some(domain)
}

/// The user of a subaddress (RFC 5233): the local part up to the first `+`.
pub fn parse_address_user_part(addr: &str) -> Option<&str> {
    let (local, domain) = addr.split_once('@')?;
    let user = local.split_once('+').map_or(local, |(user, _)| user);
    (!user.is_empty() && user.is_ascii() && !domain.is_empty()).then_some(user)
}

/// The detail of a subaddress (RFC 5233): the local part after its last `+`.
pub fn parse_address_detail_part(addr: &str) -> Option<&str> {
    let (local, domain) = addr.split_once('@')?;
    let (_, detail) = local.rsplit_once('+')?;
    (local.is_ascii() && !domain.is_empty()).then_some(detail)
}

#[cfg(test)]
mod tests {
    use super::{
        has_control_or_tab, parse_address_detail_part, parse_address_domain,
        parse_address_local_part, parse_address_user_part,
    };
    use crate::{Address, HeaderForm, HeaderValue, fields::tests::load_tests};
    use serde_json::{Value as Json, json};

    fn mailbox_json(name: Option<&str>, address: Option<&str>) -> Json {
        json!({"name": name, "address": address})
    }

    fn address_json(value: HeaderValue<'_>) -> Json {
        match value.as_address() {
            Some(list) => Json::Array(
                list.iter()
                    .map(|item| match item {
                        Address::Mailbox(mailbox) => {
                            json!({"mailbox": mailbox_json(mailbox.name(), mailbox.address())})
                        }
                        Address::Group(group) => json!({"group": {
                            "name": group.name(),
                            "mailboxes": group
                                .mailboxes()
                                .map(|mailbox| mailbox_json(mailbox.name(), mailbox.address()))
                                .collect::<Vec<_>>(),
                        }}),
                    })
                    .collect(),
            ),
            None => Json::Null,
        }
    }

    fn parse(header: &str) -> Json {
        address_json(HeaderForm::Addresses.parse(header.as_bytes()).value())
    }

    fn mailbox(name: Option<&str>, address: Option<&str>) -> Json {
        json!({"mailbox": mailbox_json(name, address)})
    }

    #[test]
    fn address_fixtures() {
        let tests = load_tests("address.json");
        assert_eq!(tests.len(), 156);
        for (header, expected) in tests {
            assert_eq!(parse(&header), expected, "{header:?}");
            let crlf = header.replace("\r\n", "\n").replace('\n', "\r\n");
            assert_eq!(parse(&crlf), expected, "{crlf:?}");
        }
    }

    // An encoded word at the end of an unquoted word of a display name is decoded
    #[test]
    fn encoded_words_glued_to_name_text() {
        const SHOP: &str = "=?utf-8?B?5ZWG5bqX?=";
        for (name, expected) in [
            (format!("ABC{SHOP}"), "ABC\u{5546}\u{5e97}"),
            (format!("My ABC{SHOP}"), "My ABC\u{5546}\u{5e97}"),
            (format!("ABC{SHOP} DEF"), "ABC\u{5546}\u{5e97} DEF"),
            (
                format!("ABC{SHOP}{SHOP}"),
                "ABC\u{5546}\u{5e97}\u{5546}\u{5e97}",
            ),
            (
                format!("ABC{SHOP}\r\n {SHOP}"),
                "ABC\u{5546}\u{5e97}\u{5546}\u{5e97}",
            ),
            (
                format!("A{SHOP} B{SHOP}"),
                "A\u{5546}\u{5e97} B\u{5546}\u{5e97}",
            ),
            (format!("\"Q\" A{SHOP}"), "Q A\u{5546}\u{5e97}"),
            (format!("(c) A{SHOP}"), "A\u{5546}\u{5e97} (c)"),
            (
                "ABC=?utf-8?q?caf=C3?= =?UTF-8?q?=A9?=".into(),
                "ABCcaf\u{e9}",
            ),
            ("ABC=?utf-8?q?=3Cx=40y=3E=2C?=".into(), "ABC<x@y>,"),
            ("a=b=?utf-8?q?c?=".into(), "a=bc"),
        ] {
            for angle in [
                "<n@example.org>",
                " <n@example.org>",
                "\r\n <n@example.org>",
            ] {
                let header = format!("{name}{angle}\r\n");
                assert_eq!(
                    parse(&header),
                    json!([mailbox(Some(expected), Some("n@example.org"))]),
                    "{header:?}"
                );
                let header = format!("a@b.example, g: x@y.example, {name}{angle};\r\n");
                assert_eq!(
                    parse(&header),
                    json!([
                        mailbox(None, Some("a@b.example")),
                        {"group": {
                            "name": "g",
                            "mailboxes": [
                                mailbox_json(None, Some("x@y.example")),
                                mailbox_json(Some(expected), Some("n@example.org")),
                            ],
                        }},
                    ]),
                    "{header:?}"
                );
            }
        }
    }

    // A multi-byte charset is decoded only when its tables are built in
    #[test]
    fn glued_encoded_word_in_a_multi_byte_charset() {
        let expected = if cfg!(feature = "full_encoding") {
            "ABC\u{5546}\u{5e97}"
        } else {
            "ABC=?iso-2022-jp?B?GyRCPiZFORsoQg==?="
        };
        assert_eq!(
            parse("ABC=?iso-2022-jp?B?GyRCPiZFORsoQg==?= <notice@example.org>\r\n"),
            json!([mailbox(Some(expected), Some("notice@example.org"))])
        );
    }

    // Glued encoded words stay text outside of display names and when they are incomplete
    #[test]
    fn glued_encoded_words_that_stay_text() {
        const ADDRESS: Option<&str> = Some("n@example.org");
        for (header, expected) in [
            (
                "a=?utf-8?q?b?=@example.org",
                mailbox(None, Some("a=?utf-8?q?b?=@example.org")),
            ),
            (
                "<a=?utf-8?q?b?=@example.org>",
                mailbox(None, Some("a=?utf-8?q?b?=@example.org")),
            ),
            ("A=?utf-8?q?b?=", mailbox(Some("A=?utf-8?q?b?="), None)),
            ("A=?utf-8?q?b?= <>", mailbox(Some("A=?utf-8?q?b?="), None)),
            (
                "A=?utf-8?q?b?= (John)",
                mailbox(Some("John"), Some("A=?utf-8?q?b?=")),
            ),
            (
                "A=?utf-8?q?b?= <> (John)",
                mailbox(Some("John"), Some("A=?utf-8?q?b?=")),
            ),
            (
                "A=?utf-8?q?b?= (c) <n@example.org>",
                mailbox(Some("A=?utf-8?q?b?= (c)"), ADDRESS),
            ),
            (
                "n@example.org (A=?utf-8?q?b?=)",
                mailbox(Some("A=?utf-8?q?b?="), ADDRESS),
            ),
            (
                "\"A=?utf-8?q?b?=\" <n@example.org>",
                mailbox(Some("A=?utf-8?q?b?="), ADDRESS),
            ),
            (
                "a@b=?utf-8?q?c?= <n@example.org>",
                mailbox(Some("a@b=?utf-8?q?c?="), ADDRESS),
            ),
            (
                "<n@example.org> A=?utf-8?q?b?= <>",
                mailbox(Some("A=?utf-8?q?b?="), ADDRESS),
            ),
            (
                "<n@example> A=?utf-8?q?b?= <.org>",
                mailbox(Some("A=?utf-8?q?b?="), Some("n@example.org")),
            ),
            (
                "A=?utf-8?q?b?=C <n@example.org>",
                mailbox(Some("A=?utf-8?q?b?=C"), ADDRESS),
            ),
            (
                "A=?utf-8?q?b?= =?utf-8?q?c <n@example.org> ?= (John)",
                mailbox(Some("A=?utf-8?q?b?= c <n@example.org>  (John)"), None),
            ),
            (
                "A=?utf-8?q?b <n@example.org>",
                mailbox(Some("A=?utf-8?q?b"), ADDRESS),
            ),
            (
                "A=?utf-8?b?!?= <n@example.org>",
                mailbox(Some("A=?utf-8?b?!?="), ADDRESS),
            ),
            (
                "A=?x-none?q?b?= <n@example.org>",
                mailbox(Some("A=?x-none?q?b?="), ADDRESS),
            ),
            (
                "A=?utf-8?q?b?=: n@example.org;",
                json!({"group": {
                    "name": "A=?utf-8?q?b?=",
                    "mailboxes": [mailbox_json(None, ADDRESS)],
                }}),
            ),
        ] {
            assert_eq!(
                parse(&format!("{header}\r\n")),
                json!([expected]),
                "{header:?}"
            );
        }
    }

    // Items after a plain mailbox are read, whatever separates them and whatever they are.
    #[test]
    fn items_after_a_plain_mailbox() {
        let first = mailbox(None, Some("a@b.example"));
        let named = |name| mailbox(Some(name), Some("c@d.example"));
        for separator in [";", ",", " ; ", " , ", "\r\n ;\r\n ", "\r\n ,\r\n "] {
            for (rest, expected) in [
                ("c@d.example", mailbox(None, Some("c@d.example"))),
                ("Jo <c@d.example>", named("Jo")),
                (r#""x\"y" <c@d.example>"#, named("x\"y")),
                ("=?utf-8?q?Jo?= <c@d.example>", named("Jo")),
                (
                    "g: c@d.example;",
                    json!({"group": {
                        "name": "g",
                        "mailboxes": [mailbox_json(None, Some("c@d.example"))],
                    }}),
                ),
            ] {
                let header = format!("a@b.example{separator}{rest}\r\n");
                assert_eq!(parse(&header), json!([first, expected]), "{header:?}");
                let header = format!("a@b.example{separator}{rest}, a@b.example\r\n");
                assert_eq!(
                    parse(&header),
                    json!([first, expected, first]),
                    "{header:?}"
                );
            }
            let header = format!("a@b.example{separator}\r\n");
            assert_eq!(parse(&header), json!([first]), "{header:?}");
        }
    }

    #[test]
    fn control_scan_matches_reference() {
        // The word-at-a-time scan agrees with a byte-by-byte check
        for filler in [b'a', b' ', 0x21, 0x7e, 0x80, 0xa0, 0xff] {
            for len in 0..20 {
                for at in 0..len {
                    for byte in 0..=u8::MAX {
                        let mut bytes = vec![filler; len];
                        if let Some(slot) = bytes.get_mut(at) {
                            *slot = byte;
                        }
                        let expected = bytes.iter().any(|&byte| byte < b' ' || byte == 0x7f);
                        assert_eq!(has_control_or_tab(&bytes), expected, "{bytes:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn issue_98_document_order() {
        let parsed = HeaderForm::Addresses.parse(b" a@b.c, g: d@e.f;, h@i.j\n");
        let list = parsed.value().as_address().expect("address list");
        assert!(list.has_groups());
        assert_eq!(
            list.mailboxes()
                .filter_map(|mailbox| mailbox.address())
                .collect::<Vec<_>>(),
            ["a@b.c", "d@e.f", "h@i.j"]
        );
        let groups: Vec<_> = list
            .groups()
            .map(|(name, run)| {
                (
                    name,
                    run.filter_map(|mailbox| mailbox.address())
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            groups,
            [
                (None, vec!["a@b.c"]),
                (Some("g"), vec!["d@e.f"]),
                (None, vec!["h@i.j"])
            ]
        );
    }

    #[test]
    fn baseline_quirks_kept() {
        let parsed = HeaderForm::Addresses.parse(b"J\xf6rg <a@b.com>\n");
        assert_eq!(
            address_json(parsed.value()),
            json!([mailbox(Some("J\u{fffd}rg"), Some("a@b.com"))])
        );
    }

    #[test]
    fn simple_values_borrow() {
        for header in [
            &b"john@example.com\n"[..],
            b" John Smith <john@example.com>\r\n",
            b"\"Smith, John\" <john@example.com>,\n\tjane@example.com\n",
            b"Friends: a@b.c, <d@e.f>;\n",
            b"<mailto:list@example.com> (List)\n",
        ] {
            let parsed = HeaderForm::Addresses.parse(header);
            assert!(parsed.value().as_address().is_some());
            assert!(
                parsed
                    .data
                    .as_ref()
                    .is_some_and(|data| data.strings.is_empty()),
                "{:?}",
                String::from_utf8_lossy(header)
            );
        }
    }

    #[test]
    fn address_parts() {
        for (address, local, domain, user, detail) in [
            (
                "user@example.com",
                Some("user"),
                Some("example.com"),
                Some("user"),
                None,
            ),
            (
                "user+tag@example.com",
                Some("user+tag"),
                Some("example.com"),
                Some("user"),
                Some("tag"),
            ),
            ("a+b+c@d", Some("a+b+c"), Some("d"), Some("a"), Some("c")),
            ("a+@b", Some("a+"), Some("b"), Some("a"), Some("")),
            ("+a@b", Some("+a"), Some("b"), None, Some("a")),
            ("+@b", Some("+"), Some("b"), None, Some("")),
            ("@example.com", None, None, None, None),
            ("user@", None, None, None, None),
            ("user", None, None, None, None),
            ("", None, None, None, None),
            ("us\u{e9}r@example.com", None, None, None, None),
            (
                "user@ex\u{e1}mple.com",
                Some("user"),
                Some("ex\u{e1}mple.com"),
                Some("user"),
                None,
            ),
            ("a+\u{e9}@b", None, None, Some("a"), None),
            ("a@b+c@d", Some("a"), Some("b+c@d"), Some("a"), None),
            ("a+b@@", Some("a+b"), Some("@"), Some("a"), Some("b")),
            ("a+b", None, None, None, None),
        ] {
            assert_eq!(parse_address_local_part(address), local, "{address:?}");
            assert_eq!(parse_address_domain(address), domain, "{address:?}");
            assert_eq!(parse_address_user_part(address), user, "{address:?}");
            assert_eq!(parse_address_detail_part(address), detail, "{address:?}");
        }
    }
}
