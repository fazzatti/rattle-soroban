//! Dynamic input compared against Rust's own full-string conversions.
use super::Pair;
use soroban_sdk::Bytes;

#[test]
fn all_bytes_survive_conversion_or_malformed_input_is_rejected() {
    let p = Pair::new("editions");
    for word in [
        0u32,
        u32::MAX,
        0xed_a0_80_41,
        0xf4_90_80_80,
        u32::from_be_bytes(*b"Id9!"),
        u32::from_be_bytes(*b"A\xce\xa3 "),
        u32::from_be_bytes(*b"A\xce\xa3B"),
        u32::from_be_bytes(*b"\xce\xa3\xce\xa3"),
        u32::from_be_bytes(*b"A'\xce\xa3"),
        u32::from_be_bytes(*b"A\xce\xa3'"),
        u32::from_be_bytes(*b"\xcd\x85\xce\xa3"),
        u32::from_be_bytes(*b"\xc4\xb0\xc3\x9f"),
        u32::from_be_bytes(*b"\xce\x90\xc2\xa2"),
        u32::from_be_bytes(*b"\xef\xac\x83x"),
        u32::from_be_bytes(*b"\xf0\x90\x90\x80"),
        u32::from_be_bytes(*b"\xf0\x9f\x9a\x80"),
    ] {
        let data = word.to_be_bytes();
        let input = core::str::from_utf8(&data).unwrap_or("");
        let bytes = |s: String| Bytes::from_slice(p.env(), s.as_bytes());
        p.returns("lower", (word,), bytes(input.to_lowercase()));
        p.returns("upper", (word,), bytes(input.to_uppercase()));
    }
}

#[test]
fn editing_and_archiving_use_utf8_byte_lengths() {
    let p = Pair::new("editions");
    let bytes = |s: &str| Bytes::from_slice(p.env(), s.as_bytes());
    for flag in [false, true] {
        p.returns("code", (flag,), bytes(if flag { "πID" } else { "πid" }));
        p.returns(
            "separator",
            (flag,),
            bytes(if flag { "a—b" } else { "a/b" }),
        );
        p.returns("archive", (flag,), bytes(if flag { "π2" } else { "π1" }));
    }
    for n in [0u32, 1, 2, 3, 7, 8, u32::MAX] {
        p.returns(
            "prefix",
            (n,),
            bytes(&"a/b/".replacen('/', ":", n as usize)),
        );
        p.returns("rule", (n,), bytes(&"·".repeat((n % 8) as usize)));
    }
}
