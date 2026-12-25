/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use encodify::base64;
use mail_parser::{
    HeaderForm, HeaderName, HeaderValue, Message, MessageBuffers, MessageParser, ParsedValue,
    Source,
};
use std::{
    panic::{RefUnwindSafe, UnwindSafe},
    sync::Barrier,
    thread,
};

const HOPS: &str = "Received: from a.example (a.example [192.0.2.1]) by b.example with ESMTPS id 1;\r\n\tThu, 24 Dec 2026 10:20:30 +0100\r\n\
Received: \r\n\
Received: from c.example by a.example with SMTP id 2; Thu, 24 Dec 2026 10:20:29 +0100\r\n";

const fn has_auto_traits<T: Send + Sync + UnwindSafe + RefUnwindSafe + Clone>() {}

// Values that are parsed on first read keep the auto traits of messages and buffers.
const _: () = has_auto_traits::<Message<'static>>();
const _: () = has_auto_traits::<MessageBuffers>();
const _: () = has_auto_traits::<ParsedValue<'static>>();

fn nested(depth: usize) -> String {
    let inner = match depth {
        0 => "Subject: end\r\n\r\nbody\r\n".to_string(),
        _ => {
            let encoded = base64::MIME.encode(nested(depth - 1).as_bytes());
            format!(
                "Content-Type: multipart/mixed; boundary=b{depth}\r\n\r\n\
                 --b{depth}\r\nContent-Type: message/rfc822\r\nContent-Transfer-Encoding: base64\r\n\r\n\
                 {encoded}\r\n\
                 --b{depth}\r\nContent-Type: message/rfc822\r\n\r\n\
                 Received: by plain{depth}.example; Thu, 24 Dec 2026 10:20:30 +0100\r\n{HOPS}\
                 Subject: plain\r\n\r\nplain\r\n\
                 --b{depth}--\r\n"
            )
        }
    };
    format!("Received: by hop{depth}.example\r\n{HOPS}{inner}")
}

fn check(message: &Message<'_>, reverse: bool) -> usize {
    let mut headers = message
        .parts()
        .flat_map(|part| part.headers().iter())
        .filter(|header| header.name() == HeaderName::Received)
        .collect::<Vec<_>>();
    if reverse {
        headers.reverse();
    }
    for header in &headers {
        assert_eq!(
            header.value(),
            HeaderForm::Received.parse(header.raw_value()).value(),
            "{:?}",
            String::from_utf8_lossy(header.raw_value())
        );
    }
    headers.len()
}

fn by(message: &Message<'_>) -> Vec<String> {
    message
        .headers()
        .iter()
        .filter_map(|header| match header.value() {
            HeaderValue::Received(received) => received.by().map(|host| host.to_string()),
            _ => None,
        })
        .collect()
}

// Every message reads its own fields, in plain and in decoded nested messages, in any order.
#[test]
fn nested_messages() {
    let raw = nested(3);
    let message = MessageParser::new().parse(raw.as_bytes()).expect("parses");
    let decoded = message
        .messages()
        .filter(|message| matches!(message.source(), Source::Decoded(_)))
        .count();
    assert_eq!(decoded, 3 + 2);
    assert_eq!(check(&message, true), 4 * 4 + 3 * 4);
    let message = MessageParser::new().parse(raw.as_bytes()).expect("parses");
    assert_eq!(check(&message, false), 4 * 4 + 3 * 4);
}

// Decoded messages side by side, most of them without the field.
#[test]
fn sibling_messages() {
    let mut raw = format!("{HOPS}Content-Type: multipart/mixed; boundary=b\r\n\r\n");
    for index in 0..40 {
        let field = match index % 3 {
            0 => format!("Received: by host{index}.example\r\n{HOPS}"),
            _ => String::new(),
        };
        let encoded = base64::MIME.encode(format!("{field}Subject: x\r\n\r\nx\r\n").as_bytes());
        raw.push_str(&format!(
            "--b\r\nContent-Type: message/rfc822\r\nContent-Transfer-Encoding: base64\r\n\r\n{encoded}\r\n"
        ));
    }
    raw.push_str("--b--\r\n");
    for reverse in [false, true] {
        let message = MessageParser::new().parse(raw.as_bytes()).expect("parses");
        assert_eq!(check(&message, reverse), 3 + 14 * 4);
    }
}

// Threads that read the same message for the first time together get the same values.
#[test]
fn concurrent_first_reads() {
    let raw = nested(2);
    let parser = MessageParser::new();
    for _ in 0..50 {
        let message = parser.parse(raw.as_bytes()).expect("parses");
        let barrier = Barrier::new(4);
        thread::scope(|scope| {
            for reader in 0..4 {
                let (message, barrier) = (&message, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    assert_eq!(check(message, reader % 2 == 0), 3 * 4 + 2 * 4);
                });
            }
        });
    }
}

// A clone has the values of the original, before and after they are read.
#[test]
fn clones() {
    let raw = nested(2);
    let message = MessageParser::new().parse(raw.as_bytes()).expect("parses");
    let before = message.clone();
    let count = check(&message, false);
    let after = message.clone();
    drop(message);
    assert_eq!(check(&before, false), count);
    assert_eq!(check(&after, false), count);
    assert_eq!(check(&after.into_owned(), true), count);
}

// Reused buffers hold no value of the message before.
#[test]
fn reused_buffers() {
    let parser = MessageParser::new();
    let mut buffers = MessageBuffers::new();
    let inputs = [
        nested(2),
        "Received: by one.example\r\n\r\n".to_string(),
        "Subject: none\r\n\r\n".to_string(),
        "Received: by two.example\r\nReceived: by three.example\r\n\r\n".to_string(),
        nested(1),
    ];
    for read in [true, false, true] {
        for raw in &inputs {
            let message = parser
                .parse_with(raw.as_bytes(), &mut buffers)
                .expect("parses");
            if read {
                let fresh = parser.parse(raw.as_bytes()).expect("parses");
                check(&message, false);
                assert_eq!(by(&message), by(&fresh));
            }
            buffers = message.into_buffers();
        }
    }
}

// A decoded message that is read first from reused buffers has its own values.
#[test]
fn reused_buffers_decoded_first() {
    let parser = MessageParser::new();
    let mut buffers = MessageBuffers::new();
    for host in ["one.example", "two.example", "three.example"] {
        let inner = base64::MIME.encode(format!("Received: by {host}\r\n\r\n").as_bytes());
        let raw = format!(
            "Received: by outer.example\r\nContent-Type: message/rfc822\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{inner}\r\n"
        );
        let message = parser
            .parse_with(raw.as_bytes(), &mut buffers)
            .expect("parses");
        let decoded = message
            .messages()
            .find(|message| matches!(message.source(), Source::Decoded(_)))
            .expect("nested message");
        assert_eq!(
            decoded
                .received()
                .and_then(|value| value.by().map(|by| by.to_string())),
            Some(host.to_string())
        );
        assert_eq!(by(&message), ["outer.example"]);
        buffers = message.into_buffers();
    }
}
