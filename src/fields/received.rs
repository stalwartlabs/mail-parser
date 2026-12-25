/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use super::{FieldCtx, date};
use crate::{
    DateTime, Greeting, Protocol, TlsVersion,
    store::{HostEntry, ReceivedEntry, Str, Value},
};
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    ops::Range,
};

impl FieldCtx<'_> {
    #[inline(never)]
    pub(crate) fn parse_received(&mut self, value: Range<usize>) -> Value {
        parse_entry(self.src(), value).map_or(Value::Empty, |entry| self.received(entry))
    }
}

#[inline(never)]
pub(crate) fn parse_entry(src: &[u8], value: Range<usize>) -> Option<ReceivedEntry> {
    let entry = Grammar::new(src, value).run();
    (entry != ReceivedEntry::EMPTY).then_some(entry)
}

const LOWER_ALPHA: u16 = 1;
const UPPER_ALPHA: u16 = 1 << 1;
const LOWER_HEX: u16 = 1 << 2;
const UPPER_HEX: u16 = 1 << 3;
const DIGIT: u16 = 1 << 4;
const DOT: u16 = 1 << 5;
const AT: u16 = 1 << 6;
const PLUS: u16 = 1 << 7;
const MINUS: u16 = 1 << 8;
const UNDERSCORE: u16 = 1 << 9;
const OTHER: u16 = 1 << 10;
const UTF: u16 = 1 << 11;
const COLON: u16 = 1 << 12;
const SPACE: u16 = 1 << 13;
const SEPARATOR: u16 = 1 << 14;

const ALPHA: u16 = LOWER_ALPHA | UPPER_ALPHA;
const HEX: u16 = LOWER_HEX | UPPER_HEX;
const LETTER: u16 = ALPHA | HEX;
const LOWER: u16 = LOWER_ALPHA | LOWER_HEX;
const ALNUM: u16 = LETTER | DIGIT;
const HEX_DIGIT: u16 = HEX | DIGIT;
const WORD: u16 = ALNUM | DOT | AT | PLUS | MINUS | UNDERSCORE | OTHER | UTF;

const IN_COMMENT: u8 = 1;
const IN_BRACKET: u8 = 1 << 1;

const MAX_VALUE: usize = u32::MAX as usize;
const MAX_COLONS: u8 = 7;
const UNSET: i64 = i64::MAX;
const MAX_KEYWORD: usize = 11;
const MIN_CIPHER: usize = 7;

static CLASS: [u16; 256] = {
    let mut table = [0; 256];
    let mut byte = 0;
    while byte < table.len() {
        table[byte] = byte_class(byte as u8);
        byte += 1;
    }
    table
};

const fn byte_class(byte: u8) -> u16 {
    match byte {
        b'0'..=b'9' => DIGIT,
        b'a'..=b'f' => LOWER_HEX,
        b'g'..=b'z' => LOWER_ALPHA,
        b'A'..=b'F' => UPPER_HEX,
        b'G'..=b'Z' => UPPER_ALPHA,
        b'.' => DOT,
        b'@' => AT,
        b'+' => PLUS,
        b'-' => MINUS,
        b'_' => UNDERSCORE,
        b':' => COLON,
        b' ' | b'\t' | b'\r' | b'\n' => SPACE,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'=' | b';' | b'/' | b'"' | b',' => SEPARATOR,
        0x7f..=0xff => UTF,
        _ => OTHER,
    }
}

fn class(byte: u8) -> u16 {
    CLASS[usize::from(byte)]
}

const KEYWORDS: [(&[u8], Kind); 78] = [
    (b"from", Kind::From),
    (b"by", Kind::By),
    (b"for", Kind::For),
    (b"id", Kind::Id),
    (b"via", Kind::Via),
    (b"with", Kind::With),
    (b"ident", Kind::Ident),
    (b"helo", Kind::Greeting(Greeting::Helo)),
    (b"ehlo", Kind::Greeting(Greeting::Ehlo)),
    (b"lhlo", Kind::Greeting(Greeting::Lhlo)),
    (b"jan", Kind::Month(1)),
    (b"feb", Kind::Month(2)),
    (b"mar", Kind::Month(3)),
    (b"apr", Kind::Month(4)),
    (b"may", Kind::Month(5)),
    (b"jun", Kind::Month(6)),
    (b"jul", Kind::Month(7)),
    (b"aug", Kind::Month(8)),
    (b"sep", Kind::Month(9)),
    (b"oct", Kind::Month(10)),
    (b"nov", Kind::Month(11)),
    (b"dec", Kind::Month(12)),
    (b"smtp", Kind::Protocol(Protocol::SMTP)),
    (b"bsmtp", Kind::Protocol(Protocol::SMTP)),
    (b"smtpd", Kind::Protocol(Protocol::SMTP)),
    (b"smtpsvc", Kind::Protocol(Protocol::SMTP)),
    (b"localbsmtp", Kind::Protocol(Protocol::SMTP)),
    (b"esmtp", Kind::Protocol(Protocol::ESMTP)),
    (b"localesmtp", Kind::Protocol(Protocol::ESMTP)),
    (b"esmtpa", Kind::Protocol(Protocol::ESMTPA)),
    (b"asmtp", Kind::Protocol(Protocol::ESMTPA)),
    (b"esmtps", Kind::Protocol(Protocol::ESMTPS)),
    (b"esmtptls", Kind::Protocol(Protocol::ESMTPS)),
    (b"localesmtps", Kind::Protocol(Protocol::ESMTPS)),
    (b"esmtpsa", Kind::Protocol(Protocol::ESMTPSA)),
    (b"lmtp", Kind::Protocol(Protocol::LMTP)),
    (b"lsmtp", Kind::Protocol(Protocol::LMTP)),
    (b"lmtpa", Kind::Protocol(Protocol::LMTPA)),
    (b"lmtps", Kind::Protocol(Protocol::LMTPS)),
    (b"lmtpsa", Kind::Protocol(Protocol::LMTPSA)),
    (b"mms", Kind::Protocol(Protocol::MMS)),
    (b"utf8smtp", Kind::Protocol(Protocol::UTF8SMTP)),
    (b"utf8smtpa", Kind::Protocol(Protocol::UTF8SMTPA)),
    (b"utf8smtps", Kind::Protocol(Protocol::UTF8SMTPS)),
    (b"utf8smtpsa", Kind::Protocol(Protocol::UTF8SMTPSA)),
    (b"utf8lmtp", Kind::Protocol(Protocol::UTF8LMTP)),
    (b"utf8lmtpa", Kind::Protocol(Protocol::UTF8LMTPA)),
    (b"utf8lmtps", Kind::Protocol(Protocol::UTF8LMTPS)),
    (b"utf8lmtpsa", Kind::Protocol(Protocol::UTF8LMTPSA)),
    (b"http", Kind::Protocol(Protocol::HTTP)),
    (b"httpu", Kind::Protocol(Protocol::HTTP)),
    (b"httprest", Kind::Protocol(Protocol::HTTP)),
    (b"https", Kind::Protocol(Protocol::HTTPS)),
    (b"imap", Kind::Protocol(Protocol::IMAP)),
    (b"pop3", Kind::Protocol(Protocol::POP3)),
    (b"local", Kind::Protocol(Protocol::Local)),
    (b"socket", Kind::Protocol(Protocol::Local)),
    (b"stdin", Kind::Protocol(Protocol::Local)),
    (b"ssl2", Kind::Tls(TlsVersion::SSLv2)),
    (b"sslv2", Kind::Tls(TlsVersion::SSLv2)),
    (b"ssl3", Kind::Tls(TlsVersion::SSLv3)),
    (b"sslv3", Kind::Tls(TlsVersion::SSLv3)),
    (b"tls1", Kind::Tls(TlsVersion::TLSv1_0)),
    (b"tlsv1", Kind::Tls(TlsVersion::TLSv1_0)),
    (b"tls10", Kind::Tls(TlsVersion::TLSv1_0)),
    (b"tlsv10", Kind::Tls(TlsVersion::TLSv1_0)),
    (b"tls11", Kind::Tls(TlsVersion::TLSv1_1)),
    (b"tlsv11", Kind::Tls(TlsVersion::TLSv1_1)),
    (b"tls12", Kind::Tls(TlsVersion::TLSv1_2)),
    (b"tlsv12", Kind::Tls(TlsVersion::TLSv1_2)),
    (b"tls13", Kind::Tls(TlsVersion::TLSv1_3)),
    (b"tlsv13", Kind::Tls(TlsVersion::TLSv1_3)),
    (b"dtls10", Kind::Tls(TlsVersion::DTLSv1_0)),
    (b"dtlsv10", Kind::Tls(TlsVersion::DTLSv1_0)),
    (b"dtls12", Kind::Tls(TlsVersion::DTLSv1_2)),
    (b"dtlsv12", Kind::Tls(TlsVersion::DTLSv1_2)),
    (b"dtls13", Kind::Tls(TlsVersion::DTLSv1_3)),
    (b"dtlsv13", Kind::Tls(TlsVersion::DTLSv1_3)),
];

static KEYWORD_STARTS: [u32; MAX_KEYWORD + 1] = {
    let mut starts = [0; MAX_KEYWORD + 1];
    let mut index = 0;
    while index < KEYWORDS.len() {
        let keyword = KEYWORDS[index].0;
        starts[keyword.len()] |= 1 << (keyword[0] - b'a');
        index += 1;
    }
    starts
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    BracketOpen,
    BracketClose,
    AngleOpen,
    AngleClose,
    ParenOpen,
    ParenClose,
    Semicolon,
    Colon,
    Equal,
    Slash,
    Quote,
    Comma,
    From,
    By,
    For,
    Id,
    Via,
    With,
    Ident,
    Greeting(Greeting),
    Protocol(Protocol),
    Tls(TlsVersion),
    Month(u8),
    Word,
}

impl Kind {
    fn is_separator(self) -> bool {
        matches!(
            self,
            Kind::BracketOpen
                | Kind::BracketClose
                | Kind::AngleOpen
                | Kind::AngleClose
                | Kind::ParenOpen
                | Kind::ParenClose
                | Kind::Semicolon
                | Kind::Colon
                | Kind::Equal
                | Kind::Slash
                | Kind::Quote
                | Kind::Comma
        )
    }

    fn is_inert(self) -> bool {
        self != Kind::Semicolon && self.is_separator()
    }

    fn of_word(text: &[u8], mask: u16, colons: u8) -> Kind {
        if colons != 0 || mask & LETTER == 0 || mask & (AT | PLUS | UTF) != 0 {
            Kind::Word
        } else if mask & !ALNUM == 0 {
            Kind::keyword(text)
        } else {
            Kind::decorated_keyword(text, mask)
        }
    }

    fn keyword(text: &[u8]) -> Kind {
        let starts = KEYWORD_STARTS.get(text.len()).copied().unwrap_or_default();
        let letter = text
            .first()
            .map_or(u8::MAX, |byte| (byte | 0x20).wrapping_sub(b'a'));
        if letter < 26 && starts & (1 << letter) != 0 {
            Kind::lookup(text)
        } else {
            Kind::Word
        }
    }

    fn lookup(text: &[u8]) -> Kind {
        hashify::map_ignore_case!(text, Kind,
            "from" => Kind::From,
            "by" => Kind::By,
            "for" => Kind::For,
            "id" => Kind::Id,
            "via" => Kind::Via,
            "with" => Kind::With,
            "ident" => Kind::Ident,
            "helo" => Kind::Greeting(Greeting::Helo),
            "ehlo" => Kind::Greeting(Greeting::Ehlo),
            "lhlo" => Kind::Greeting(Greeting::Lhlo),
            "jan" => Kind::Month(1),
            "feb" => Kind::Month(2),
            "mar" => Kind::Month(3),
            "apr" => Kind::Month(4),
            "may" => Kind::Month(5),
            "jun" => Kind::Month(6),
            "jul" => Kind::Month(7),
            "aug" => Kind::Month(8),
            "sep" => Kind::Month(9),
            "oct" => Kind::Month(10),
            "nov" => Kind::Month(11),
            "dec" => Kind::Month(12),
            "smtp" => Kind::Protocol(Protocol::SMTP),
            "bsmtp" => Kind::Protocol(Protocol::SMTP),
            "smtpd" => Kind::Protocol(Protocol::SMTP),
            "smtpsvc" => Kind::Protocol(Protocol::SMTP),
            "localbsmtp" => Kind::Protocol(Protocol::SMTP),
            "esmtp" => Kind::Protocol(Protocol::ESMTP),
            "localesmtp" => Kind::Protocol(Protocol::ESMTP),
            "esmtpa" => Kind::Protocol(Protocol::ESMTPA),
            "asmtp" => Kind::Protocol(Protocol::ESMTPA),
            "esmtps" => Kind::Protocol(Protocol::ESMTPS),
            "esmtptls" => Kind::Protocol(Protocol::ESMTPS),
            "localesmtps" => Kind::Protocol(Protocol::ESMTPS),
            "esmtpsa" => Kind::Protocol(Protocol::ESMTPSA),
            "lmtp" => Kind::Protocol(Protocol::LMTP),
            "lsmtp" => Kind::Protocol(Protocol::LMTP),
            "lmtpa" => Kind::Protocol(Protocol::LMTPA),
            "lmtps" => Kind::Protocol(Protocol::LMTPS),
            "lmtpsa" => Kind::Protocol(Protocol::LMTPSA),
            "mms" => Kind::Protocol(Protocol::MMS),
            "utf8smtp" => Kind::Protocol(Protocol::UTF8SMTP),
            "utf8smtpa" => Kind::Protocol(Protocol::UTF8SMTPA),
            "utf8smtps" => Kind::Protocol(Protocol::UTF8SMTPS),
            "utf8smtpsa" => Kind::Protocol(Protocol::UTF8SMTPSA),
            "utf8lmtp" => Kind::Protocol(Protocol::UTF8LMTP),
            "utf8lmtpa" => Kind::Protocol(Protocol::UTF8LMTPA),
            "utf8lmtps" => Kind::Protocol(Protocol::UTF8LMTPS),
            "utf8lmtpsa" => Kind::Protocol(Protocol::UTF8LMTPSA),
            "http" => Kind::Protocol(Protocol::HTTP),
            "httpu" => Kind::Protocol(Protocol::HTTP),
            "httprest" => Kind::Protocol(Protocol::HTTP),
            "https" => Kind::Protocol(Protocol::HTTPS),
            "imap" => Kind::Protocol(Protocol::IMAP),
            "pop3" => Kind::Protocol(Protocol::POP3),
            "local" => Kind::Protocol(Protocol::Local),
            "socket" => Kind::Protocol(Protocol::Local),
            "stdin" => Kind::Protocol(Protocol::Local),
            "ssl2" => Kind::Tls(TlsVersion::SSLv2),
            "sslv2" => Kind::Tls(TlsVersion::SSLv2),
            "ssl3" => Kind::Tls(TlsVersion::SSLv3),
            "sslv3" => Kind::Tls(TlsVersion::SSLv3),
            "tls1" => Kind::Tls(TlsVersion::TLSv1_0),
            "tlsv1" => Kind::Tls(TlsVersion::TLSv1_0),
            "tls10" => Kind::Tls(TlsVersion::TLSv1_0),
            "tlsv10" => Kind::Tls(TlsVersion::TLSv1_0),
            "tls11" => Kind::Tls(TlsVersion::TLSv1_1),
            "tlsv11" => Kind::Tls(TlsVersion::TLSv1_1),
            "tls12" => Kind::Tls(TlsVersion::TLSv1_2),
            "tlsv12" => Kind::Tls(TlsVersion::TLSv1_2),
            "tls13" => Kind::Tls(TlsVersion::TLSv1_3),
            "tlsv13" => Kind::Tls(TlsVersion::TLSv1_3),
            "dtls10" => Kind::Tls(TlsVersion::DTLSv1_0),
            "dtlsv10" => Kind::Tls(TlsVersion::DTLSv1_0),
            "dtls12" => Kind::Tls(TlsVersion::DTLSv1_2),
            "dtlsv12" => Kind::Tls(TlsVersion::DTLSv1_2),
            "dtls13" => Kind::Tls(TlsVersion::DTLSv1_3),
            "dtlsv13" => Kind::Tls(TlsVersion::DTLSv1_3),
        )
        .copied()
        .unwrap_or(Kind::Word)
    }

    fn decorated_keyword(text: &[u8], mask: u16) -> Kind {
        let first = text
            .iter()
            .find(|byte| byte.is_ascii_alphanumeric())
            .map(u8::to_ascii_lowercase);
        let candidate = if mask & DIGIT == 0 {
            matches!(first, Some(b'l' | b'e'))
        } else {
            matches!(first, Some(b't' | b'd'))
        };
        if candidate {
            Kind::decorated_lookup(text, mask)
        } else {
            Kind::Word
        }
    }

    fn decorated_lookup(text: &[u8], mask: u16) -> Kind {
        let letters = text
            .iter()
            .filter(|byte| byte.is_ascii_alphanumeric())
            .map(u8::to_ascii_lowercase);
        let mut alnum = [0u8; MAX_KEYWORD];
        let mut len = 0;
        for byte in letters {
            let Some(slot) = alnum.get_mut(len) else {
                return Kind::Word;
            };
            *slot = byte;
            len += 1;
        }
        let alnum = alnum.get(..len).unwrap_or_default();
        if mask & DIGIT == 0 {
            if mask & !(ALNUM | MINUS) != 0 {
                return Kind::Word;
            }
            hashify::map!(alnum, Kind,
                "localesmtp" => Kind::Protocol(Protocol::ESMTP),
                "localesmtps" => Kind::Protocol(Protocol::ESMTPS),
                "esmtptls" => Kind::Protocol(Protocol::ESMTPS),
                "localbsmtp" => Kind::Protocol(Protocol::SMTP),
            )
            .copied()
            .unwrap_or(Kind::Word)
        } else {
            let version = hashify::fnc_map!(alnum,
                "tls10" => return Kind::Tls(TlsVersion::TLSv1_0),
                "tls11" => return Kind::Tls(TlsVersion::TLSv1_1),
                "tls12" => return Kind::Tls(TlsVersion::TLSv1_2),
                "tls13" => return Kind::Tls(TlsVersion::TLSv1_3),
                "tlsv10" => TlsVersion::TLSv1_0,
                "tlsv11" => TlsVersion::TLSv1_1,
                "tlsv12" => TlsVersion::TLSv1_2,
                "tlsv13" => TlsVersion::TLSv1_3,
                "dtls10" => TlsVersion::DTLSv1_0,
                "dtlsv10" => TlsVersion::DTLSv1_0,
                "dtls12" => TlsVersion::DTLSv1_2,
                "dtlsv12" => TlsVersion::DTLSv1_2,
                "dtls13" => TlsVersion::DTLSv1_3,
                "dtlsv13" => TlsVersion::DTLSv1_3,
                _ => return Kind::Word
            );
            if mask & MINUS == 0 {
                Kind::Tls(version)
            } else {
                Kind::Word
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Token {
    start: u32,
    end: u32,
    kind: Kind,
    mask: u16,
    colons: u8,
    flags: u8,
}

impl Token {
    fn separator(kind: Kind) -> Token {
        Token {
            start: 0,
            end: 0,
            kind,
            mask: 0,
            colons: 0,
            flags: 0,
        }
    }

    fn in_comment(&self) -> bool {
        self.flags & IN_COMMENT != 0
    }

    fn in_bracket(&self) -> bool {
        self.flags & IN_BRACKET != 0
    }

    fn range(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }

    fn text<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        bytes.get(self.range()).unwrap_or_default()
    }

    fn ip(&self, bytes: &[u8]) -> Option<IpAddr> {
        if self.kind != Kind::Word {
            return None;
        }
        let text = self.text(bytes);
        if self.colons == 0 {
            if self.mask & DOT == 0 || self.mask & !(DIGIT | DOT) != 0 {
                return None;
            }
            ipv4(text).map(IpAddr::V4)
        } else {
            if self.colons < 2
                || self.mask & HEX_DIGIT == 0
                || self.mask & !(HEX_DIGIT | COLON | DOT) != 0
            {
                return None;
            }
            std::str::from_utf8(text)
                .ok()?
                .parse::<Ipv6Addr>()
                .ok()
                .map(IpAddr::V6)
        }
    }

    fn integer(&self, bytes: &[u8]) -> Option<i64> {
        if self.kind != Kind::Word
            || self.colons != 0
            || self.mask & DIGIT == 0
            || self.mask & !(DIGIT | PLUS | MINUS) != 0
        {
            return None;
        }
        let text = self.text(bytes);
        let (negative, digits) = match text.split_first() {
            Some((b'-', digits)) => (true, digits),
            Some((b'+', digits)) => (false, digits),
            _ => (false, text),
        };
        if digits.is_empty() {
            return None;
        }
        digits.iter().try_fold(0i64, |value, &byte| {
            let digit = i64::from(byte.checked_sub(b'0').filter(|digit| *digit <= 9)?);
            let value = value.checked_mul(10)?;
            if negative {
                value.checked_sub(digit)
            } else {
                value.checked_add(digit)
            }
        })
    }

    fn is_email(&self, bytes: &[u8]) -> bool {
        self.kind == Kind::Word
            && self.mask & AT != 0
            && self.mask & LETTER != 0
            && self
                .text(bytes)
                .iter()
                .filter(|&&byte| byte == b'@')
                .count()
                == 1
    }

    fn is_domain(&self) -> bool {
        self.kind == Kind::Word
            && self.colons == 0
            && self.mask & LETTER != 0
            && self.mask & DOT != 0
            && self.mask & (AT | OTHER | UNDERSCORE | PLUS) == 0
    }

    fn is_cipher(&self, bytes: &[u8]) -> bool {
        if self.kind != Kind::Word
            || self.colons != 0
            || self.range().len() < MIN_CIPHER
            || self.mask & (LOWER | DOT | AT | PLUS | OTHER | UTF) != 0
            || self.mask & DIGIT == 0
            || self.mask & (UNDERSCORE | MINUS) == 0
        {
            return false;
        }
        let mut prefix = [0u8; 3];
        let mut letters = self
            .text(bytes)
            .iter()
            .filter(|byte| byte.is_ascii_alphanumeric());
        for slot in &mut prefix {
            match letters.next() {
                Some(byte) => *slot = byte.to_ascii_lowercase(),
                None => return false,
            }
        }
        hashify::set!(
            prefix, "rsa", "ecd", "dhe", "psk", "srp", "aes", "des", "tls"
        )
    }
}

fn ipv4(text: &[u8]) -> Option<Ipv4Addr> {
    let mut octets = [0u8; 4];
    let mut groups = text.split(|&byte| byte == b'.');
    for octet in &mut octets {
        let group = groups.next()?;
        if group.is_empty() || group.len() > 3 || (group.len() > 1 && group.first() == Some(&b'0'))
        {
            return None;
        }
        let value = group.iter().try_fold(0u16, |value, &byte| {
            byte.is_ascii_digit()
                .then(|| value * 10 + u16::from(byte - b'0'))
        })?;
        *octet = u8::try_from(value).ok()?;
    }
    groups.next().is_none().then_some(Ipv4Addr::from(octets))
}

struct Tokenizer<'a> {
    bytes: &'a [u8],
    pos: usize,
    pending: Option<Kind>,
    comment_depth: u32,
    in_bracket: bool,
    in_quote: bool,
    in_date: bool,
}

impl<'a> Tokenizer<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Tokenizer {
            bytes,
            pos: 0,
            pending: None,
            comment_depth: 0,
            in_bracket: false,
            in_quote: false,
            in_date: false,
        }
    }

    #[inline]
    fn next(&mut self, skip_inert: bool) -> Option<Token> {
        match self.pending.take() {
            Some(kind) if !(skip_inert && kind.is_inert()) => Some(Token::separator(kind)),
            _ => self.scan(skip_inert),
        }
    }

    #[inline(never)]
    fn scan(&mut self, skip_inert: bool) -> Option<Token> {
        let bytes = self.bytes;
        let mut start = self.pos;
        let first = loop {
            let Some(&byte) = bytes.get(start) else {
                self.pos = start;
                return None;
            };
            let class = class(byte);
            if class & WORD != 0 || (class == COLON && !self.in_date) {
                break class;
            }
            start += 1;
            if class != SPACE
                && let Some(kind) = self.separator(byte)
                && !(skip_inert && kind.is_inert())
            {
                self.pos = start;
                return Some(Token::separator(kind));
            }
        };
        let flags = (u8::from(self.comment_depth > 0) * IN_COMMENT)
            | (u8::from(self.in_bracket) * IN_BRACKET);
        let mut mask = first;
        let mut colons = u8::from(first == COLON);
        let mut end = start + 1;
        self.pos = loop {
            let Some(&byte) = bytes.get(end) else {
                break end;
            };
            let class = class(byte);
            if class & WORD == 0 {
                if class != COLON
                    || self.in_date
                    || mask & !(HEX_DIGIT | COLON) != 0
                    || colons == MAX_COLONS
                {
                    if class != SPACE {
                        self.pending = self.separator(byte);
                    }
                    break end + 1;
                }
                colons += 1;
            }
            mask |= class;
            end += 1;
        };
        let text = bytes.get(start..end).unwrap_or_default();
        Some(Token {
            start: start as u32,
            end: end as u32,
            kind: Kind::of_word(text, mask, colons),
            mask,
            colons,
            flags,
        })
    }

    fn fixed_date(&mut self) -> Option<[i64; 7]> {
        let mut cursor = Cursor {
            rest: self.bytes.get(self.pos..).unwrap_or_default(),
        };
        cursor.skip_space();
        let (&[ref name @ .., b',', b' '], rest) = cursor.rest.split_first_chunk::<5>()? else {
            return None;
        };
        if !is_day_name(name) {
            return None;
        }
        let (day, rest) = match rest {
            [tens, units, b' ', rest @ ..] => (digits(&[*tens, *units], 2)?, rest),
            [units, b' ', rest @ ..] => (digits(&[*units], 1)?, rest),
            _ => return None,
        };
        let (fields, rest) = date::fixed_fields(rest)?;
        let Kind::Month(month) = Kind::keyword(&fields.month) else {
            return None;
        };
        if rest.first().is_some_and(|&byte| class(byte) & WORD != 0) {
            return None;
        }
        self.pos = self.bytes.len() - rest.len();
        let zone = i64::from(fields.zone);
        Some([
            day,
            i64::from(month),
            i64::from(fields.year),
            i64::from(fields.hour),
            i64::from(fields.minute),
            i64::from(fields.second),
            if fields.tz_before_gmt { -zone } else { zone },
        ])
    }

    fn canonical_date(&mut self) -> Option<[i64; 7]> {
        if !self.in_date {
            return None;
        }
        self.fixed_date().or_else(|| self.spaced_date())
    }

    fn spaced_date(&mut self) -> Option<[i64; 7]> {
        let mut cursor = Cursor {
            rest: self.bytes.get(self.pos..).unwrap_or_default(),
        };
        let mut token = cursor.token();
        if is_day_name(token) {
            cursor.byte(b',');
            token = cursor.token();
        }
        let day = digits(token, 2)?;
        let Kind::Month(month) = Kind::keyword(cursor.token()) else {
            return None;
        };
        let year = digits(cursor.token(), 4)?;
        let hour = digits(cursor.token(), 2)?;
        cursor.byte(b':').then_some(())?;
        let minute = digits(cursor.token(), 2)?;
        let (second, zone) = if cursor.byte(b':') {
            (digits(cursor.token(), 2)?, zone_offset(cursor.token())?)
        } else {
            (0, cursor.zone()?)
        };
        self.pos = self.bytes.len() - cursor.rest.len();
        Some([day, i64::from(month), year, hour, minute, second, zone])
    }

    #[inline]
    fn separator(&mut self, byte: u8) -> Option<Kind> {
        Some(match byte {
            b'(' => {
                if !self.in_quote {
                    self.comment_depth = self.comment_depth.saturating_add(1);
                }
                Kind::ParenOpen
            }
            b')' => {
                if !self.in_quote {
                    self.comment_depth = self.comment_depth.saturating_sub(1);
                }
                Kind::ParenClose
            }
            b'[' => {
                if !self.in_quote {
                    self.in_bracket = true;
                }
                Kind::BracketOpen
            }
            b']' => {
                if !self.in_quote {
                    self.in_bracket = false;
                }
                Kind::BracketClose
            }
            b';' => {
                if self.comment_depth == 0 {
                    self.in_date = true;
                }
                Kind::Semicolon
            }
            b'"' => {
                self.in_quote = !self.in_quote;
                Kind::Quote
            }
            b'<' => Kind::AngleOpen,
            b'>' => Kind::AngleClose,
            b'=' => Kind::Equal,
            b'/' => Kind::Slash,
            b',' => Kind::Comma,
            b':' => Kind::Colon,
            _ => return None,
        })
    }
}

struct Cursor<'a> {
    rest: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn skip_space(&mut self) {
        let spaces = self
            .rest
            .iter()
            .position(|&byte| class(byte) != SPACE)
            .unwrap_or(self.rest.len());
        self.rest = self.rest.get(spaces..).unwrap_or_default();
    }

    fn token(&mut self) -> &'a [u8] {
        self.skip_space();
        let len = self
            .rest
            .iter()
            .position(|&byte| class(byte) & WORD == 0)
            .unwrap_or(self.rest.len());
        let (token, rest) = self.rest.split_at(len);
        self.rest = rest;
        token
    }

    fn byte(&mut self, byte: u8) -> bool {
        self.skip_space();
        match self.rest.split_first() {
            Some((&first, rest)) if first == byte => {
                self.rest = rest;
                true
            }
            _ => false,
        }
    }

    fn zone(&self) -> Option<i64> {
        let mut cursor = Cursor { rest: self.rest };
        while cursor.byte(b'(') {
            let comment = cursor
                .rest
                .iter()
                .position(|byte| matches!(byte, b'(' | b')' | b'\\' | b';'))
                .unwrap_or(cursor.rest.len());
            cursor.rest = cursor.rest.get(comment..).unwrap_or_default();
            cursor.byte(b')').then_some(())?;
        }
        let zone = cursor.token();
        let is_zone = zone
            .first()
            .is_some_and(|&byte| class(byte) & (LETTER | PLUS | MINUS) != 0)
            && !is_day_name(zone)
            && !hashify::set_ignore_case!(zone, "am", "pm", "a.m.", "p.m.")
            && !matches!(Kind::keyword(zone), Kind::Month(_));
        is_zone.then(|| {
            zone_offset(zone)
                .or_else(|| named_zone(zone))
                .unwrap_or(UNSET)
        })
    }
}

fn is_day_name(token: &[u8]) -> bool {
    hashify::set_ignore_case!(token, "mon", "tue", "wed", "thu", "fri", "sat", "sun")
}

fn digits(token: &[u8], max: usize) -> Option<i64> {
    if token.is_empty() || token.len() > max {
        return None;
    }
    token.iter().try_fold(0, |value, &byte| {
        byte.is_ascii_digit()
            .then(|| value * 10 + i64::from(byte - b'0'))
    })
}

fn zone_offset(token: &[u8]) -> Option<i64> {
    let (&sign, digits_part) = token.split_first()?;
    let value = digits(digits_part, 4).filter(|_| digits_part.len() == 4)?;
    match sign {
        b'+' => Some(value),
        b'-' => Some(-value),
        _ => None,
    }
}

fn named_zone(token: &[u8]) -> Option<i64> {
    match date::obs_zone(*token.as_array()?) {
        hours @ ..0 => Some(i64::from(100 * hours)),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Other,
    From,
    Date,
}

const ZONE_PART: usize = 6;

struct DateParts {
    parts: [i64; 7],
    len: usize,
}

impl DateParts {
    fn push(&mut self, value: i64) {
        if let Some(part) = self.parts.get_mut(self.len) {
            *part = value;
            self.len += 1;
        }
    }

    fn build(&self) -> Option<DateTime> {
        let [day, month, year, hour, minute, second, zone] = self.parts;
        if second == UNSET {
            return None;
        }
        let (zone, is_plus) = match zone {
            UNSET => (0, false),
            zone => (zone.unsigned_abs(), zone >= 0),
        };
        Some(DateTime {
            year: u16::try_from(date::full_year(u32::try_from(year).ok()?)).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
            hour: u8::try_from(hour).ok()?,
            minute: u8::try_from(minute).ok()?,
            second: u8::try_from(second).ok()?,
            tz_hour: u8::try_from(zone / 100).ok()?,
            tz_minute: (zone % 100) as u8,
            tz_before_gmt: !is_plus,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Nothing,
    From,
    By,
    Helo,
    Id,
    Via,
    Ident,
    For,
    With,
}

impl Expect {
    fn skips(self, kind: Kind) -> bool {
        match self {
            Expect::From => kind == Kind::BracketOpen,
            Expect::By => matches!(kind, Kind::BracketOpen | Kind::AngleOpen),
            Expect::Helo => matches!(kind, Kind::Equal | Kind::BracketOpen | Kind::Colon),
            Expect::Id | Expect::Ident => matches!(
                kind,
                Kind::Equal | Kind::AngleOpen | Kind::BracketOpen | Kind::Colon
            ),
            Expect::Via => kind == Kind::Equal,
            Expect::For => matches!(kind, Kind::Equal | Kind::AngleOpen),
            Expect::Nothing | Expect::With => false,
        }
    }
}

struct Grammar<'a> {
    src: &'a [u8],
    bytes: &'a [u8],
    base: usize,
    tokens: Tokenizer<'a>,
    entry: ReceivedEntry,
    state: State,
    expect: Expect,
    date: DateParts,
}

impl<'a> Grammar<'a> {
    fn new(src: &'a [u8], value: Range<usize>) -> Self {
        let bytes = src.get(value.clone()).unwrap_or_default();
        let bytes = bytes.get(..MAX_VALUE).unwrap_or(bytes);
        Grammar {
            src,
            bytes,
            base: value.start,
            tokens: Tokenizer::new(bytes),
            entry: ReceivedEntry::EMPTY,
            state: State::Other,
            expect: Expect::Nothing,
            date: DateParts {
                parts: [UNSET; 7],
                len: 0,
            },
        }
    }

    fn run(mut self) -> ReceivedEntry {
        while let Some(token) = self.tokens.next(self.expect == Expect::Nothing) {
            if self.expect == Expect::Nothing || !self.expected(&token) {
                self.dispatch(&token);
            }
        }
        self.entry.date = self.date.build();
        self.entry
    }

    fn expected(&mut self, token: &Token) -> bool {
        let expect = self.expect;
        if expect.skips(token.kind) {
            return true;
        }
        match expect {
            Expect::With => match token.kind {
                Kind::Protocol(protocol) => self.entry.with = Some(protocol),
                Kind::Semicolon
                | Kind::Tls(_)
                | Kind::By
                | Kind::For
                | Kind::From
                | Kind::Id
                | Kind::Via
                | Kind::With => {
                    self.expect = Expect::Nothing;
                    return false;
                }
                _ => return true,
            },
            Expect::For => {
                if !token.is_email(self.bytes) {
                    self.expect = Expect::Nothing;
                    return false;
                }
                self.entry.for_ = self.text(token.range());
            }
            _ if token.kind.is_separator() => {
                self.expect = Expect::Nothing;
                return false;
            }
            Expect::From => self.entry.from = self.host(token),
            Expect::By => self.entry.by = self.host(token),
            Expect::Helo => self.entry.helo = self.host(token),
            Expect::Id => self.entry.id = self.text(token.range()),
            Expect::Via => self.entry.via = self.text(token.range()),
            Expect::Ident => self.entry.ident = self.text(token.range()),
            Expect::Nothing => return false,
        }
        self.expect = Expect::Nothing;
        true
    }

    fn dispatch(&mut self, token: &Token) {
        let in_comment = token.in_comment();
        match token.kind {
            Kind::From if self.entry.from == HostEntry::None => {
                self.clause(Expect::From, State::From);
            }
            Kind::By if !in_comment => self.clause(Expect::By, State::Other),
            Kind::For if !in_comment => self.clause(Expect::For, State::Other),
            Kind::Semicolon => {
                self.state = State::Date;
                if let Some(parts) = self.tokens.canonical_date() {
                    parts
                        .into_iter()
                        .take_while(|&part| part != UNSET)
                        .for_each(|part| self.date.push(part));
                }
            }
            Kind::Id if !in_comment => self.clause(Expect::Id, State::Other),
            Kind::With if !in_comment => self.clause(Expect::With, State::Other),
            Kind::Via if !in_comment => self.clause(Expect::Via, State::Other),
            Kind::Ident if in_comment => self.expect = Expect::Ident,
            Kind::Greeting(greeting) if self.state == State::From && in_comment => {
                self.entry.helo_cmd = Some(greeting);
                self.expect = Expect::Helo;
            }
            Kind::Month(month) if self.state == State::Date => {
                self.date.push(i64::from(month));
            }
            Kind::Tls(version) if in_comment && self.entry.tls_version.is_none() => {
                self.entry.tls_version = Some(version);
            }
            Kind::Word => self.word(token),
            _ => (),
        }
    }

    fn clause(&mut self, expect: Expect, state: State) {
        self.expect = expect;
        self.state = state;
    }

    fn word(&mut self, token: &Token) {
        let in_comment = token.in_comment();
        match self.state {
            State::From => {
                if let Some(ip) = token.ip(self.bytes) {
                    if token.in_bracket() || (in_comment && self.entry.from_ip.is_none()) {
                        self.entry.from_ip = Some(ip);
                    }
                    return;
                }
                if token.is_domain() {
                    if in_comment {
                        self.entry.from_iprev = self.text(token.range());
                    }
                    return;
                }
                if token.is_email(self.bytes) {
                    let range = token.range();
                    let end = range.end - usize::from(token.text(self.bytes).ends_with(b"@"));
                    self.entry.ident = self.text(range.start..end);
                    return;
                }
            }
            State::Date => {
                if let Some(value) = token.integer(self.bytes) {
                    self.date.push(value);
                    return;
                }
                if !in_comment
                    && self.date.len == ZONE_PART
                    && let Some(zone) = named_zone(token.text(self.bytes))
                {
                    self.date.push(zone);
                    return;
                }
            }
            State::Other => (),
        }
        if (in_comment || self.entry.tls_cipher.is_none()) && token.is_cipher(self.bytes) {
            self.entry.tls_cipher = self.text(token.range());
        }
    }

    fn host(&self, token: &Token) -> HostEntry {
        match token.ip(self.bytes) {
            Some(ip) => HostEntry::Ip(ip),
            None => HostEntry::Name(self.text(token.range())),
        }
    }

    fn text(&self, range: Range<usize>) -> Str {
        Str::borrow(self.src, self.base + range.start..self.base + range.end).unwrap_or(Str::EMPTY)
    }
}

#[cfg(test)]
mod tests {
    use crate::{HeaderForm, Host, MessageParser, Received, fields::tests::load_tests};
    use serde_json::{Map, Value as Json, json};

    fn host_json(host: Host<'_>) -> Json {
        match host {
            Host::Name(name) => json!({ "Name": name }),
            Host::IpAddr(ip) => json!({ "IpAddr": ip.to_string() }),
        }
    }

    fn received_json(received: Received<'_>) -> Json {
        let debug = |value: &dyn std::fmt::Debug| json!(format!("{value:?}"));
        let fields = [
            ("from", received.from().map(host_json)),
            (
                "from_ip",
                received.from_ip().map(|ip| json!(ip.to_string())),
            ),
            ("from_iprev", received.from_iprev().map(|text| json!(text))),
            ("by", received.by().map(host_json)),
            ("for_", received.for_().map(|text| json!(text))),
            ("with", received.with().map(|with| debug(&with))),
            (
                "tls_version",
                received.tls_version().map(|version| debug(&version)),
            ),
            ("tls_cipher", received.tls_cipher().map(|text| json!(text))),
            ("id", received.id().map(|text| json!(text))),
            ("ident", received.ident().map(|text| json!(text))),
            ("helo", received.helo().map(host_json)),
            ("helo_cmd", received.helo_cmd().map(|cmd| debug(&cmd))),
            ("via", received.via().map(|text| json!(text))),
            (
                "date",
                received.date().map(|date| {
                    json!({
                        "year": date.year,
                        "month": date.month,
                        "day": date.day,
                        "hour": date.hour,
                        "minute": date.minute,
                        "second": date.second,
                        "tz_before_gmt": date.tz_before_gmt,
                        "tz_hour": date.tz_hour,
                        "tz_minute": date.tz_minute,
                    })
                }),
            ),
        ];
        Json::Object(
            fields
                .into_iter()
                .filter_map(|(name, value)| Some((name.to_string(), value?)))
                .collect::<Map<_, _>>(),
        )
    }

    fn parse(header: &[u8]) -> Json {
        HeaderForm::Received
            .parse(header)
            .value()
            .as_received()
            .map_or(Json::Null, received_json)
    }

    fn without_nulls(expected: Json) -> Json {
        match expected {
            Json::Object(fields) => Json::Object(
                fields
                    .into_iter()
                    .filter(|(_, value)| !value.is_null())
                    .collect(),
            ),
            other => other,
        }
    }

    #[test]
    fn received_fixtures() {
        let tests = load_tests("received.json");
        assert_eq!(tests.len(), 202);
        for (header, expected) in tests {
            assert_eq!(
                parse(header.as_bytes()),
                without_nulls(expected),
                "{header:?}"
            );
        }
    }

    #[test]
    fn received_edge_cases() {
        assert_eq!(
            parse(b"from \xff\xfe by y\n"),
            json!({ "from": { "Name": "" }, "by": { "Name": "y" } })
        );
    }

    // A separator right after a keyword ends the clause, unless the clause skips it.
    #[test]
    fn separator_after_a_keyword() {
        for (header, expected) in [
            ("by(x.example) with SMTP\n", json!({ "with": "SMTP" })),
            ("by (x.example) with SMTP\n", json!({ "with": "SMTP" })),
            (
                "by[x.example] with SMTP\n",
                json!({ "by": { "Name": "x.example" }, "with": "SMTP" }),
            ),
        ] {
            assert_eq!(parse(header.as_bytes()), expected, "{header:?}");
        }
    }

    // A word holds at most seven colons.
    #[test]
    fn colons_in_a_word() {
        for (id, expected) in [
            ("1:2:3:4:5:6:7", "1:2:3:4:5:6:7"),
            ("1:2:3:4:5:6:7:8", "1:2:3:4:5:6:7:8"),
            ("1:2:3:4:5:6:7:8:9", "1:2:3:4:5:6:7:8"),
        ] {
            assert_eq!(
                parse(format!("id {id}\n").as_bytes()),
                json!({ "id": expected }),
                "{id:?}"
            );
        }
    }

    #[test]
    fn ipv4_matches_std() {
        const GROUPS: [&str; 22] = [
            "", "0", "00", "01", "1", "9", "10", "99", "100", "199", "200", "249", "250", "255",
            "256", "299", "300", "999", "0000", "1000", "025", "x",
        ];
        let mut text = String::with_capacity(32);
        for a in GROUPS {
            for b in GROUPS {
                for c in GROUPS {
                    for d in GROUPS {
                        for tail in ["", ".", ".1", "..1"] {
                            text.clear();
                            text.push_str(&[a, b, c, d].join("."));
                            text.push_str(tail);
                            assert_eq!(
                                super::ipv4(text.as_bytes()),
                                text.parse::<std::net::Ipv4Addr>().ok(),
                                "{text:?}"
                            );
                        }
                    }
                }
            }
        }
        for text in [
            "1.2.3", "1.2", "1", "", ".", "...", "1..2.3", "+1.2.3.4", "1.2.3.4 ",
        ] {
            assert_eq!(super::ipv4(text.as_bytes()), text.parse().ok(), "{text:?}");
        }
    }

    #[test]
    fn keyword_table() {
        for (keyword, kind) in super::KEYWORDS {
            assert_eq!(super::Kind::keyword(keyword), kind, "{keyword:?}");
            let upper = keyword.to_ascii_uppercase();
            assert_eq!(super::Kind::keyword(&upper), kind, "{upper:?}");
        }
    }

    // The fixed layout reader only accepts dates that the token reader reads the same way.
    #[test]
    fn fixed_dates_match_the_token_reader() {
        const BYTES: &[u8] = b"0159:;,+-( )\t\r\nXajJNn.@/\"\xff";
        let read = |text: &[u8]| {
            let mut fixed = super::Tokenizer::new(text);
            let parts = fixed.fixed_date();
            if parts.is_some() {
                let mut spaced = super::Tokenizer::new(text);
                assert_eq!(
                    (parts, fixed.pos),
                    (spaced.spaced_date(), spaced.pos),
                    "{:?}",
                    String::from_utf8_lossy(text)
                );
            }
            parts.is_some()
        };
        for text in [
            "Thu, 24 Dec 2026 10:20:30 +0130",
            " \r\n\tfri, 1 may 0026 00:00:00 -0800 (PST)\r\n",
            "SUN, 03 JAN 1999 23:59:60 -9999;x",
        ] {
            assert!(read(text.as_bytes()), "{text:?}");
            for pos in 0..text.len() {
                for &byte in BYTES {
                    let mut changed = text.as_bytes().to_vec();
                    changed[pos] = byte;
                    read(&changed);
                    changed.insert(pos, byte);
                    read(&changed);
                }
                read(&text.as_bytes()[..pos]);
            }
        }
        assert!(!read(b"Thu, 24 Xan 2026 10:20:30 +0130"));
        assert!(!read(b"Thu, 24 Dec 2026 10:20:30 +01301"));
    }

    fn date(text: &str) -> Option<String> {
        HeaderForm::Received
            .parse(format!("by x; {text}\n").as_bytes())
            .value()
            .as_received()
            .and_then(|received| received.date())
            .map(|date| date.to_rfc3339())
    }

    fn mixed_case(zone: &str) -> String {
        let (first, rest) = zone.split_at(1);
        first.to_string() + &rest.to_ascii_lowercase()
    }

    // The zone names of RFC 5322 section 4.3, in any case, give their offset, except inside a comment.
    #[test]
    fn named_zones() {
        for (zone, expected) in [
            ("EST", "-05:00"),
            ("EDT", "-04:00"),
            ("CST", "-06:00"),
            ("CDT", "-05:00"),
            ("MST", "-07:00"),
            ("MDT", "-06:00"),
            ("PST", "-08:00"),
            ("PDT", "-07:00"),
        ] {
            for (day, zone) in [
                ("", zone.to_string()),
                ("Thu, ", zone.to_ascii_lowercase()),
                ("", mixed_case(zone)),
            ] {
                assert_eq!(
                    date(&format!("{day}24 Dec 2026 10:00:00 {zone}")),
                    Some(format!("2026-12-24T10:00:00{expected}")),
                    "{zone}"
                );
            }
            assert_eq!(
                date(&format!("Thu, 24 Dec 2026 10:00:00 +0100 ({zone})")),
                Some("2026-12-24T10:00:00+01:00".to_string())
            );
            assert_eq!(
                date(&format!("Thu, 24 Dec 2026 10:00:00 ({zone})")),
                date("Thu, 24 Dec 2026 10:00:00")
            );
        }
        for zone in ["GMT", "UT", "UTC", "Z"] {
            assert_eq!(
                date(&format!("Thu, 24 Dec 2026 10:00:00 {zone}")),
                date("Thu, 24 Dec 2026 10:00:00")
            );
        }
    }

    // RFC 5322 section 4.3: years of two and three digits.
    #[test]
    fn short_years() {
        for (year, expected) in [
            ("26", "2026"),
            ("99", "1999"),
            ("126", "2026"),
            ("1000", "1000"),
        ] {
            for zone in ["+0000", "+0000 (UTC)"] {
                assert_eq!(
                    date(&format!("Thu, 24 Dec {year} 10:00:00 {zone}")),
                    Some(format!("{expected}-12-24T10:00:00Z")),
                    "{year}"
                );
            }
        }
    }

    // RFC 5322 section 3.3: the seconds are optional.
    #[test]
    fn times_without_seconds() {
        for (time, expected) in [
            ("10:20 +0100", "10:20:00+01:00"),
            ("10:20 -0800", "10:20:00-08:00"),
            ("10:20 -0800 (PST)", "10:20:00-08:00"),
            ("10 : 20\r\n\t+0130", "10:20:00+01:30"),
            ("10:20 (CET) +0100", "10:20:00+01:00"),
            ("10:20 (a) (b) +0100", "10:20:00+01:00"),
            ("10:20 (CET 5) +0100", "10:20:00+01:00"),
            ("10:20 (Eastern 5) EST", "10:20:00-05:00"),
            ("10:20 EST", "10:20:00-05:00"),
            ("10:20 pdt", "10:20:00-07:00"),
            ("10:20 GMT", "10:20:00Z"),
            ("10:20 UT", "10:20:00Z"),
            ("10:20 CET +0100", "10:20:00+01:00"),
            ("10:20 (c) :30 +0100", "10:20:30+01:00"),
            ("10:20 30 +0100", "10:20:30+01:00"),
            ("10:20:30", "10:20:30Z"),
            ("10:20:30 EST", "10:20:30-05:00"),
        ] {
            for day in ["Thu, 24 Dec 2026", "24 Dec 26"] {
                assert_eq!(
                    date(&format!("{day} {time}")),
                    Some(format!("2026-12-24T{expected}")),
                    "{day} {time:?}"
                );
            }
        }
        for time in ["10:20", "10:20 PM", "10:20 am", "10:20 p.m.", "10:20 A.M."] {
            assert_eq!(date(&format!("Thu, 24 Dec 2026 {time}")), None, "{time}");
        }
        assert_eq!(date("Thu Dec 24 10:20:30 EST 2026"), None);
        assert_eq!(date("Thu, 24 Dec 2026 l0:20:30 +1000"), None);
        assert_eq!(date("Thu, 24 Dec 2026 10:20 Thu, 300 Dec"), None);
    }

    // RFC 4291 section 2.2: an IPv6 address may end with an IPv4 address.
    #[test]
    fn ipv6_with_embedded_ipv4() {
        for (text, expected) in [
            ("64:ff9b::192.0.2.33", Some("64:ff9b::c000:221")),
            ("::ffff:192.0.2.33", Some("::ffff:192.0.2.33")),
            ("::192.0.2.33", Some("::c000:221")),
            ("1:2:3:4:5:6:192.0.2.33", Some("1:2:3:4:5:6:c000:221")),
            ("2001:DB8::5:192.0.2.33", Some("2001:db8::5:c000:221")),
            ("1:2:3:4:5:192.0.2.33", None),
            ("64:ff9b::192.0.2", None),
            ("64:ff9b::192.0.2.256", None),
            ("::", None),
        ] {
            let header = format!("from a ([IPv6:{text}]) by [IPv6:{text}]\n");
            let parsed = HeaderForm::Received.parse(header.as_bytes());
            let value = parsed.value();
            let from_ip = value.as_received().and_then(|received| received.from_ip());
            assert_eq!(
                from_ip.map(|ip| ip.to_string()).as_deref(),
                expected,
                "{text}"
            );
        }
    }

    // A number too large for its field gives no date. Smaller ones are kept as they are.
    #[test]
    fn numbers_out_of_range() {
        for (text, is_kept) in [
            ("Thu, 255 Dec 2026 10:20:30 +0000", true),
            ("Thu, 256 Dec 2026 10:20:30 +0000", false),
            ("24 255 2026 10:20:30 +0000", true),
            ("24 256 2026 10:20:30 +0000", false),
            ("Thu, 24 Dec 2026 10:255:30 +0000", true),
            ("Thu, 24 Dec 2026 10:256:30 +0000", false),
            ("Thu, 24 Dec 2026 10:20:75 +0000", true),
            ("Thu, 24 Dec 2026 10:20:255 +0000", true),
            ("Thu, 24 Dec 2026 10:20:256 +0000", false),
            ("Thu, 24 Dec 2026 10:20:300 +0000", false),
            ("Thu, 24 Dec 2026 10:20:30 +9999", true),
            ("Thu, 24 Dec 2026 10:20:30 +25599", true),
            ("Thu, 24 Dec 2026 10:20:30 -25599", true),
            ("Thu, 24 Dec 2026 10:20:30 +25600", false),
            ("Thu, 24 Dec 2026 10:20:30 -25600", false),
        ] {
            assert_eq!(date(text).is_some(), is_kept, "{text:?}");
        }
    }

    // An hour above 255 gives no date instead of a wrapped hour.
    #[test]
    fn hour_out_of_range() {
        assert_eq!(date("Thu, 24 Dec 2026 266:00:00 +0000"), None);
        assert_eq!(date("Thu, 24 Dec 2026 256:00:00 +0000"), None);
    }

    // A year above 65535 gives no date instead of a wrapped year.
    #[test]
    fn year_out_of_range() {
        assert_eq!(date("Thu, 24 Dec 67562 10:00:00 +0000"), None);
        assert_eq!(date("Thu, 24 Dec 65536 10:00:00 +0000"), None);
    }

    #[test]
    fn received_truncated_fold() {
        for message in [
            &b"Received:\n\t"[..],
            b"Received:\r\n ",
            b"Received: x\r\n ",
            b"Received: x\r\n\t",
            b"Received: x\n ",
            b"Received: x\n\t",
            b"Received: x\r\n  ",
            b"Received: x\r\n \t",
            b"Received: x\r\n \t ",
            b"Received: x\r\n \r",
            b"Received: x\r\n \r\n",
            b"Received: x\r\n \r\nbody",
            b"Received: x\r\n y\r\n ",
            b"Received: x;\r\n ",
            b"To: a@b\r\nReceived: x\r\n ",
            b"Received: from x (y)\r\n\t",
            b"Received: from x by y;\r\n\t",
            b"Received: ",
            b"Received:",
            b"Received: x",
        ] {
            let parser = MessageParser::default();
            let _ = parser.parse(message);
            let _ = parser.parse_headers(message);
            let _ = parse(message.get(9..).unwrap_or_default());
        }
    }
}
