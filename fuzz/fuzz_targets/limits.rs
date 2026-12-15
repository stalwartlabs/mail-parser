#![no_main]

use libfuzzer_sys::fuzz_target;
use mail_parser::MessageParser;
use mail_parser_fuzz::walk::{self, Limits};

const MAX_DEPTH: u8 = 8;
const MAX_PARTS: u8 = 24;
const MAX_ENCODED: u8 = 4;
const MAX_HEADERS: u8 = 32;
const HEADER_SIZE_STEP: usize = 16;

fuzz_target!(|data: &[u8]| {
    let Some(([depth, parts, encoded, headers, header_size], raw)) = data.split_first_chunk::<5>()
    else {
        return;
    };
    let limits = Limits {
        depth: usize::from(depth % MAX_DEPTH) + 1,
        parts: usize::from(parts % MAX_PARTS) + 1,
        encoded: usize::from(encoded % MAX_ENCODED),
        headers: usize::from(headers % MAX_HEADERS),
        header_size: usize::from(*header_size) * HEADER_SIZE_STEP,
    };
    let parser = MessageParser::new()
        .max_depth(limits.depth)
        .max_parts(limits.parts)
        .max_encoded_nesting(limits.encoded)
        .max_headers(limits.headers)
        .max_header_size(limits.header_size);
    walk::run(&parser, raw, Some(limits));
});
