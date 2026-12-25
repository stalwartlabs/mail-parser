/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use super::{
    super::{super::preview::preview_html, decode_entity},
    COMMENT_OPEN, Tag, attribute_value_end, comment_close, html_to_text, html_to_text_prefix,
};
use crate::{preview_text, scan::tests::Rng};

const PIECES: &[&str] = &[
    "<p>",
    "</p>",
    "<br>",
    "<br/>",
    "<td>",
    "<b>",
    "</b>",
    "< p >",
    "< / p >",
    "<p/r>",
    "<p =x>",
    "<p=x>",
    "<a href=\"x>y\">",
    "<a href='",
    "<a b=c d>",
    "<a href = \"<\" >",
    "<a <p>",
    "<>",
    "</>",
    "</ !-- x -->",
    "<!-- <p> -->",
    "<!--",
    "-->",
    "--!>",
    "<!doctype html>",
    "<?xml?>",
    "<!>",
    "<",
    ">",
    "/",
    "=",
    "\"",
    "'",
    "!",
    "<head>",
    "</head>",
    "<3",
    "< 2",
    "<é",
    "<title>",
    "</title>",
    "<body>",
    "</body>",
    "<style>",
    "</style>",
    "<script>",
    "</script>",
    "<template>",
    "</template>",
    "<STYLE>",
    "</Style >",
    "&amp;",
    "&nbsp;",
    "&#65;",
    "&#x41;",
    "&#13;",
    "&#10;",
    "&bogus;",
    "&amp",
    "&",
    ";",
    "&;",
    "&&",
    "&#;",
    "a;b",
    " ",
    "  ",
    "\t",
    "\r\n",
    "\n",
    "\u{b}",
    "\u{1}  \u{2}",
    "\u{c}\t",
    "\u{1f}\n",
    "\0\u{8}\u{e} x",
    "\u{7f}\u{1}&amp;",
    "\0",
    "word",
    "two words",
    "a longer run of plain text, with commas.",
    "é",
    "日本語",
    "\u{a0}",
    "🙂",
    " !",
    "x ",
];

const SAMPLES: usize = if cfg!(miri) { 60 } else { 60_000 };

struct Reference {
    out: String,
    is_after_space: bool,
    is_new_line: bool,
}

impl Reference {
    fn token(&mut self, token: &mut String) {
        if token.is_empty() {
            return;
        }
        if self.is_after_space && !self.is_new_line {
            self.out.push(' ');
        }
        match decode_entity(token) {
            Some(ch) => self.out.push(ch),
            None => self.out.push_str(token),
        }
        token.clear();
        self.is_after_space = false;
        self.is_new_line = false;
    }

    fn convert(input: &str) -> String {
        let bytes = input.as_bytes();
        let mut state = Reference {
            out: String::new(),
            is_after_space: false,
            is_new_line: true,
        };
        let mut hidden = [false; 5];
        let mut token = String::new();
        let mut names = 0;
        let mut name = String::new();
        let mut in_tag = false;
        let mut in_name = false;
        let mut is_open = true;
        let mut skip_to = 0;
        for (pos, ch) in input.char_indices() {
            if pos < skip_to {
                continue;
            }
            let after = &input[pos + ch.len_utf8()..];
            let is_text = !after
                .starts_with(|ch: char| ch.is_ascii_alphabetic() || matches!(ch, '/' | '!' | '?'));
            if ch == '<' && !in_tag && is_text && hidden == [true, false, false, false, false] {
                hidden[0] = false;
            }
            let is_hidden = hidden.contains(&true);
            match ch {
                '<' if !in_tag && !is_hidden && is_text => {
                    state.token(&mut token);
                    token.push(ch);
                }
                '<' => {
                    if !in_tag && !is_hidden {
                        state.token(&mut token);
                    }
                    (in_tag, in_name, is_open, names) = (true, false, true, 0);
                    name.clear();
                }
                '>' if in_tag => {
                    in_tag = false;
                    let tag = Tag::parse(name.trim_end_matches('/').as_bytes());
                    if is_open
                        && hidden == [true, false, false, false, false]
                        && matches!(tag, Some(Tag::Body | Tag::Block | Tag::Break | Tag::Cell))
                    {
                        hidden[0] = false;
                    }
                    let is_hidden = hidden.contains(&true);
                    match tag {
                        Some(Tag::Head) => (hidden[0], hidden[4]) = (is_open, false),
                        Some(Tag::Title) => hidden[4] = is_open && hidden[0],
                        Some(Tag::Style) => hidden[1] = is_open,
                        Some(Tag::Script) => hidden[2] = is_open,
                        Some(Tag::Template) => hidden[3] = is_open,
                        Some(tag @ (Tag::Break | Tag::Block)) if !is_hidden => {
                            if tag == Tag::Break || !state.is_new_line {
                                state.out.push('\n');
                                (state.is_after_space, state.is_new_line) = (false, true);
                            }
                        }
                        Some(Tag::Cell) if !is_hidden => state.is_after_space = true,
                        _ => (),
                    }
                }
                '=' if in_tag && names > 1 => skip_to = attribute_value_end(bytes, pos + 1),
                '/' if in_tag && names == 0 => is_open = false,
                '!' if in_tag && names == 0 && bytes[pos + 1..].starts_with(COMMENT_OPEN) => {
                    match comment_close(bytes, pos + 1) {
                        Some(close) => (in_tag, skip_to) = (false, close + 1),
                        None => return state.out,
                    }
                }
                ' ' | '\t' | '\r' | '\n' if in_tag => in_name = false,
                _ if in_tag => {
                    if !in_name && ch != '/' {
                        names += 1;
                        in_name = true;
                    }
                    if in_name && names == 1 {
                        name.push(ch);
                    }
                }
                _ if is_hidden => (),
                ' ' | '\t' | '\r' | '\n' => {
                    state.token(&mut token);
                    state.is_after_space = true;
                }
                '&' => {
                    state.token(&mut token);
                    token.push(ch);
                }
                ';' => {
                    let is_end = !token.is_empty();
                    token.push(ch);
                    if is_end {
                        state.token(&mut token);
                    }
                }
                _ => token.push(ch),
            }
        }
        if !in_tag {
            state.token(&mut token);
        }
        state.out
    }
}

fn samples() -> impl Iterator<Item = String> {
    let mut rng = Rng(0x6874_6d6c_0000_0001);
    (0..SAMPLES).map(move |round| {
        let pieces = if round % 50 == 0 { 200 } else { 12 };
        (0..rng.below(pieces))
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect()
    })
}

#[test]
fn conversion_follows_the_reference() {
    for input in samples() {
        assert_eq!(
            html_to_text(&input),
            Reference::convert(&input),
            "{input:?}"
        );
    }
}

#[test]
fn head_ends_without_its_end_tag() {
    for (input, expected) in [
        (
            "<html><head><title>T</title><body><p>Hello</p></body></html>",
            "Hello\n",
        ),
        ("<head><title>T</title><p>Hello</p>", "Hello\n"),
        ("<head><title>a <br> b</title><td>Hello", "Hello"),
        ("<head><style><body></style><body>Hello", "Hello"),
        ("<head><title>T</title></p>x</head>Hello", "Hello"),
        ("<head><meta><not head>x</head>Hello", "Hello"),
        ("<head><title>T<body>x</head>Hello", "Hello"),
        ("<body><title>T</title>Hello", "THello"),
    ] {
        assert_eq!(html_to_text(input), expected, "{input:?}");
        assert_eq!(preview_html(input, 100), expected, "{input:?}");
    }
}

#[test]
fn less_than_signs_that_start_no_tag_are_text() {
    for (input, expected) in [
        ("if a <3 you", "if a <3 you"),
        ("<p>1 < 2 and 3 > 2</p>tail", "1 < 2 and 3 > 2\ntail"),
        ("a <= b <- c", "a <= b <- c"),
        ("a < ", "a <"),
        ("a < b and c > d", "a < b and c > d"),
        ("a<", "a<"),
        ("<日本>", "<日本>"),
        ("<<b>x", "<x"),
        ("<>x", "<>x"),
        ("a</b >b", "ab"),
        ("a</ 3>b", "ab"),
        ("<script>1 <3 </script>x", "x"),
        ("< p >a< / p >", "< p >a< / p >"),
        ("<head>< p >Hello", "< p >Hello"),
        ("<head><title>a < b</title>c < d<p>e", "< d\ne"),
        ("<head><style>a < b</style><p>c", "c"),
    ] {
        assert_eq!(html_to_text(input), expected, "{input:?}");
        assert_eq!(preview_html(input, 100), expected, "{input:?}");
    }
    assert!(!html_to_text_prefix("abc<", 3, &mut String::new()));
}

#[test]
fn text_runs_stop_at_every_offset() {
    for lead in 0..20 {
        for piece in PIECES {
            let input = format!("{}{piece}tail of the text{piece}", "x".repeat(lead));
            assert_eq!(
                html_to_text(&input),
                Reference::convert(&input),
                "{input:?}"
            );
        }
    }
}

#[test]
fn previews_are_cut_conversions() {
    for (index, input) in samples().enumerate().step_by(3) {
        let limit = index % 90;
        let text = Reference::convert(&input);
        assert_eq!(
            preview_html(&input, limit),
            preview_text(&text, limit),
            "{input:?}"
        );
        let mut out = String::new();
        let is_full = html_to_text_prefix(&input, limit, &mut out);
        assert!(!is_full || out.len() > limit, "{limit} {input:?}");
        assert!(out.len() <= limit + 64, "{limit} {input:?}");
    }
}
