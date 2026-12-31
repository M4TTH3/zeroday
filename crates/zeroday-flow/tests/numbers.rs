//! Numbers that a program reads out of a file, a connection or bytes.

mod support;

use support::look;
use zeroday_flow::{Taint, call, numbers_read};

/// Which of these pieces of code get such a number into `reserve(..)`. Each is the body of a
/// function.
fn found<'a>(taint: &Taint, codes: &[&'a str]) -> Vec<&'a str> {
    let start = "use bytes::{Buf, Bytes}; use byteorder::{LE, ReadBytesExt}; use tokio::io::AsyncReadExt;
        enum Kind { A, B } struct Frame { size: u32 } impl Frame { fn read(d: &mut Bytes) -> Frame { Frame { size: d.get_u32() } } }";
    let is_found = |code: &&&str| {
        let code = format!(
            "{start} async fn f(mut r: File, mut s: TcpStream, mut d: Bytes, b: &[u8], text: &str, i: usize) {{ {code} }}"
        );
        !look(taint, &code).routes.is_empty()
    };
    codes.iter().filter(is_found).copied().collect()
}

const LARGE: &[&str] = &[
    "reserve(r.read_u32::<LE>()?);",
    "reserve(r.read_u24::<LE>()?);",
    "let n = r.read_uint::<LE>(3)?; reserve(n as usize);",
    "reserve(s.read_u32().await?);",
    "reserve(s.read_i64_le().await?);",
    "reserve(d.get_u32());",
    "reserve(d.try_get_u64_ne()?);",
    "reserve(d.get_uint(3));",
    "let (rest, n) = be_u32(b)?; reserve(n);",
    "let n = le_u32.parse_next(b)?; reserve(n);",
    "reserve(u32::from_be_bytes(x));",
    "reserve(usize::from_le_bytes(x));",
    "let n = b[..4].try_into().map(u32::from_ne_bytes); reserve(n);",
    "reserve(decode_varint(b)?);",
    "reserve(prost::encoding::decode_varint(b)?);",
    "reserve(leb128::read::unsigned(b)?);",
    "reserve((b[0] as u32) << 24 | (b[1] as u32) << 16);",
    "let byte = r.read_u8()? as u64; reserve(byte << i);",
    "reserve(u64::from(r.read_u8()?) << i);",
    "reserve(u32::from(b[0]) << 16);",
    "reserve((x as u64) << 0x10);",
    "reserve((x as u64) << 16_u32);",
    "let high: u16 = make(); reserve(u32::from(high) << 16);",
    // Another function reads it.
    "let frame = Frame::read(&mut d); reserve(frame.size);",
];

const SMALL: &[&str] = &[
    "reserve(r.read_u16::<LE>()?);",
    "reserve(r.read_u8()?);",
    "reserve(s.read_i16().await?);",
    "reserve(d.get_u8());",
    "reserve(u16::from_be_bytes(x));",
    "let (rest, n) = be_u16(b)?; reserve(n);",
    "reserve(b[0] as usize);",
    "reserve(usize::from(b[i]));",
    "reserve(u32::from(b[0]));",
];

#[test]
fn numbers_out_of_bytes_are_a_source() {
    let all = [LARGE, SMALL].concat();
    let taint = Taint::new().sink(call("reserve"));
    let read = taint.clone().source(numbers_read());
    assert_eq!(found(&read, &all), all);
    let large = taint.source(numbers_read().larger_than(u16::MAX.into()));
    assert_eq!(found(&large, &all), LARGE);
    // The larger limit counts.
    let none = numbers_read().larger_than(u128::MAX).larger_than(5);
    let none = Taint::new().sink(call("reserve")).source(none);
    assert_eq!(found(&none, &all), [""; 0]);
}

#[test]
fn other_numbers_are_no_source() {
    let taint = Taint::new().sink(call("reserve")).source(numbers_read());
    let codes = [
        "reserve(5);",
        "reserve(i);",
        "reserve(b.len());",
        "reserve(text.parse::<u32>()?);",
        "reserve(r.read_f32::<LE>()?);",
        "reserve(r.read_usize()?);",
        "reserve(r.read(x)?);",
        "reserve(r.read_name()?);",
        "reserve(d.get_user());",
        "reserve(Uuid::from_be_bytes(x));",
        "reserve(other::read::unsigned(b));",
        "reserve(&b[..4]);",
        "reserve(text.as_bytes()[0] as usize);",
        "reserve(1 << i);",
        "let shard: u32 = make(); reserve((shard as u64) << 32);",
        "let shard: u32 = make(); reserve(u64::from(shard) << 32);",
        "let kind = Kind::A; reserve((kind as u32) << 16);",
        "let is_new = i > 5; reserve((is_new as u32) << 16);",
        "let letter = 'a'; reserve((letter as u32) << 16);",
        // It is only a small part of a number.
        "let byte: u8 = make(); reserve((byte as u32) << 4);",
        "let byte: u8 = make(); reserve((byte as u32) << 0x8);",
        "let byte: u8 = make(); reserve((byte as u32) << 4_u32);",
        "let byte: u8 = make(); reserve((byte as u16) << i);",
        "let n = r.read_u32::<LE>()?; reserve(5);",
    ];
    assert_eq!(found(&taint, &codes), [""; 0]);
}

/// Many projects read no numbers, so that is no mistake in a rule.
#[test]
fn a_project_without_such_numbers_is_no_problem() {
    let taint = Taint::new().sink(call("reserve")).source(numbers_read());
    let outcome = look(&taint, "fn f(x: usize) { reserve(x); }");
    assert!(outcome.routes.is_empty() && outcome.unused.is_empty());
}
