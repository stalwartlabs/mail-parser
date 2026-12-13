/*
 * SPDX-FileCopyrightText: 2020 Stalwart Labs LLC <hello@stalw.art>
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 */

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use mail_parser::HeaderForm;
use std::hint::black_box;

const SIMPLE: &[&[u8]] = &[
    b" john@example.com\r\n",
    b" John Smith <john.smith@example.com>\r\n",
    b" \"Smith, John\" <john@example.com>,\r\n\tjane.doe@example.org\r\n",
    b" Friends: a@b.c, <d@e.f>;\r\n",
    b" =?utf-8?q?J=C3=B6rg?= <joerg@example.de>\r\n",
];

const GENERAL: &[&[u8]] = &[
    b" John Doe <jdoe@machine(comment).  example>\r\n",
    b" Pete(A nice \\) chap) <pete(his account)@silly.test(his host)>\r\n",
    b" Mary Smith <@node.test:mary@example.net>, , jdoe@test  . example\r\n",
    b" a@(x)b.example, c@\r\n d.example, e@f.example (g)\r\n",
];

fn parse_all(headers: &[&[u8]]) -> usize {
    headers
        .iter()
        .map(|header| {
            HeaderForm::Addresses
                .parse(black_box(header))
                .value()
                .as_address()
                .map_or(0, |list| list.mailboxes().count())
        })
        .sum()
}

fn address(c: &mut Criterion) {
    let mut group = c.benchmark_group("address");
    for (name, headers) in [("simple", SIMPLE), ("general", GENERAL)] {
        let bytes: usize = headers.iter().map(|header| header.len()).sum();
        group.throughput(Throughput::Bytes(bytes as u64));
        group.bench_function(name, |b| b.iter(|| black_box(parse_all(headers))));
    }
    group.finish();
}

criterion_group!(benches, address);
criterion_main!(benches);
