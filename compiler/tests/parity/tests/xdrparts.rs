use super::Pair;
use soroban_sdk::{
    xdr::{ScErrorType, ScValType, VERSION, XDR_FILES_SHA256},
    String,
};

#[test]
fn sdk_constants_preserve_widths_and_the_exact_tagged_words() {
    // Check the wire words independently of the SDK constants. The upper
    // 32 bits carry the integer. The low word distinguishes signed zero,
    // unsigned zero, Void, true and false.
    let signed = |n: i32| (u64::from(n as u32) << 32) | 5;
    let unsigned = |n: u32| (u64::from(n) << 32) | 4;
    Pair::new("xdrparts").returns(
        "constants",
        (),
        (
            (256u32, 256u32),
            (signed(0), signed(i32::MIN), signed(i32::MAX)),
            (
                unsigned(0),
                unsigned(1),
                unsigned(u32::MIN),
                unsigned(u32::MAX),
            ),
            (2u64, 1u64, 0u64),
        ),
    );
}

#[test]
fn limb_helpers_preserve_all_bits_and_the_sign_of_the_high_half() {
    let p = Pair::new("xdrparts");
    for (n, hi, lo) in [
        (0u128, 0u64, 0u64),
        (u128::MAX, u64::MAX, u64::MAX),
        (1 << 127, 1 << 63, 0),
        (i128::MAX as u128, i64::MAX as u64, u64::MAX),
        (0xdead_beef_1234_0000_0001_1111_2222_5555, 314, 159),
        (1 << 64, u64::MAX, 1),
        (1 << 63, 0, 1 << 63),
    ] {
        let combined = (u128::from(hi) << 64) | u128::from(lo);
        p.returns(
            "signed",
            (n as i128, hi as i64, lo),
            ((n >> 64) as i64, n as u64, combined as i128),
        );
        p.returns(
            "unsigned",
            (n, hi, lo),
            ((n >> 64) as u64, n as u64, combined),
        );
    }
}

#[test]
fn schema_metadata_agrees_with_the_guest_crate() {
    let p = Pair::new("xdrparts");
    let text = |s: &str| String::from_str(p.env(), s);
    p.returns(
        "schema",
        (),
        (
            text(VERSION.pkg),
            text(VERSION.xdr),
            XDR_FILES_SHA256.len() as u32,
            text(XDR_FILES_SHA256[0].0),
            text(XDR_FILES_SHA256[0].1),
        ),
    );
    let limits = (
        (200u32, 1024u32, 30u32, 7u32, 15u32, 1u32),
        (7u32, 1u32, 1u32, 3u32, 7u32, 100u32),
        (20u32, 32u32, 1024u32, 1024u32, 1000u32, 1000u32),
    );
    p.returns("limits", (), limits);
    p.returns("raw_limits", (), limits);
}

#[test]
fn xdr_validity_and_representability_are_distinct() {
    let p = Pair::new("xdrparts");
    let count = ScValType::VARIANTS.len() as u32;
    let text = |s: &str| String::from_str(p.env(), s);
    for code in [0u32, u32::MAX] {
        p.returns(
            "tags",
            (code,),
            (
                text("I128"),
                text("Error"),
                ScValType::U32 as i32,
                ScErrorType::Storage as i32,
                count,
                ScErrorType::VARIANTS.len() as u32,
                count,
            ),
        );
    }
    for nonce in [i64::MIN, 0, i64::MAX] {
        p.returns("valid", (nonce,), (true, true, false, true));
    }
}

#[test]
fn unsigned_xdr_round_trips_preserve_network_order_and_reject_the_signed_tag() {
    let p = Pair::new("xdrparts");
    for n in [0u32, 1, 255, 256, 0x0102_03fd, 0x8000_0000, u32::MAX] {
        p.returns("round_trip", (n,), n);
    }
}

#[test]
fn xdr_of_private_buffers_text_and_optional_values_uses_their_exact_tags() {
    use soroban_sdk::{xdr::ToXdr, Bytes, Val};
    let p = Pair::new("xdrparts");
    let e = p.env();
    for n in [0u32, 0x436f6465, u32::MAX] {
        let a = n.to_be_bytes();
        let all = Bytes::from_slice(e, &a).to_xdr(e);
        let suffix = Bytes::from_slice(e, &a[1..]).to_xdr(e);
        let label = String::from_str(e, "Code").to_xdr(e);
        for blank in [true, false] {
            let item = if blank {
                Val::VOID.to_val().to_xdr(e)
            } else {
                n.to_xdr(e)
            };
            p.returns(
                "pack_code",
                (n, blank),
                (all.clone(), suffix.clone(), label.clone(), item),
            );
            p.returns("unpack_code", (all.clone(), blank), Some(n));
            p.returns("unpack_code", (label.clone(), blank), None::<u32>);
            p.returns("unpack_code", (suffix.clone(), blank), None::<u32>);
        }
    }
    for qualified in [true, false] {
        p.rejects("unpack_code", (Bytes::from_slice(e, &[0, 0, 0]), qualified));
    }
}

#[test]
fn xdr_errors_preserve_contract_codes_and_classify_noncontract_failures() {
    let pair = Pair::new("xdrparts");
    let word = |ty: u32, n: u32| (u64::from(n) << 32) | (u64::from(ty) << 8) | 3;
    for code in [0u32, 1, 0x8000_0000, u32::MAX] {
        pair.returns(
            "wire_errors",
            (code,),
            (
                word(0, code),
                word(0, code),
                word(3, 3),
                word(3, 3),
                word(8, 2),
                word(2, 5),
            ),
        );
    }
    let name = |s| String::from_str(pair.env(), s);
    pair.returns(
        "xdr_names",
        (),
        (
            10u32,
            10u32,
            name("MissingValue"),
            name("U32"),
            name("I32"),
            3i32,
        ),
    );
}
