use super::Pair;
use soroban_sdk::Bytes;

#[test]
fn edits_and_transfers_keep_complete_utf8_scalars() {
    let p = Pair::new("drafts");
    for star in [false, true] {
        let mark = if star { "🌟" } else { "ß" };
        p.returns(
            "heading",
            (star,),
            (6u32 + mark.len() as u32, u32::from(mark.as_bytes()[0])),
        );
        let suffix = if star { b'x' } else { b'y' };
        p.returns(
            "marker",
            (star,),
            (u32::from(b'g'), u32::from(suffix), 5u32, true),
        );
        p.returns(
            "revision",
            (star,),
            (2u32, if star { 2u32 } else { 4u32 }, 45u32),
        );
        let label = if star { b"GO" } else { b"go" };
        p.returns("seal", (star,), Bytes::from_slice(p.env(), label));
    }
    for n in [0u32, 1, 2, 4, 7, 8, 45, 127, 173, 255, 0xffff, u32::MAX] {
        let byte = n & 127;
        let expected = if byte == 45 {
            (1u32, u32::from(b'a'))
        } else {
            (2u32, byte)
        };
        p.returns("compact", (n,), expected);
        p.returns("room", (n,), (8u32, 16u32, 6u32, 24u32, 25 + n % 8, true));
        p.returns("parts", (n,), (true, 3u32, 3 + n % 8));
    }
}

#[test]
fn unicode_imports_use_strict_and_lossy_decoding() {
    let p = Pair::new("drafts");
    for code in [
        0u32, 0x4142, 0x41ff, 0xff41, 0x8080, 0xc0bf, 0xc280, 0xc3a9, 0xf09f, 0xeda0, 0xf584,
        0xffff,
    ] {
        let pair = (code as u16).to_be_bytes();
        let expected = match std::str::from_utf8(&pair) {
            Ok(s) => (true, s.len() as u32, u32::from(pair[0])),
            Err(e) => (
                false,
                e.valid_up_to() as u32,
                String::from_utf8_lossy(&pair).len() as u32,
            ),
        };
        p.returns("packet", (code,), expected);
    }
    for code in [
        0u32,
        0x00410042,
        0xd83dde80,
        0xd800dc00,
        0xd800ffff,
        0xdc00d800,
        0xd800d800,
        0xdfff0000,
        0xd7ffe000,
        0xe000ffff,
        0xdbffdfff,
        u32::MAX,
    ] {
        let units = [(code >> 16) as u16, code as u16];
        let valid = String::from_utf16(&units).is_ok();
        let text = String::from_utf16_lossy(&units);
        p.returns(
            "wide",
            (code,),
            if valid { text.len() as u32 } else { 0u32 },
        );
        p.returns(
            "repair",
            (code,),
            (text.len() as u32, u32::from(text.as_bytes()[0])),
        );
    }
}

#[test]
fn receipt_preserves_the_rust_format_and_only_evaluates_the_batch_once() {
    let p = Pair::new("drafts");
    for (order, paid, data) in [
        (7, true, &b"AZ"[..]),
        (u32::MAX, false, b""),
        (0, true, &[0, 9, 255]),
    ] {
        let batch = Bytes::from_slice(p.env(), data);
        let expected = format!("{{{order}}} paid={paid} batch={batch:?}/{batch:?}");
        p.returns(
            "receipt",
            (order, paid, batch),
            (Bytes::from_slice(p.env(), expected.as_bytes()), 1u32),
        );
    }
}

#[test]
fn settlement_counters_format_extrema_decimals_and_mixed_entries() {
    use soroban_sdk::{IntoVal, Map, Val, Vec};
    let p = Pair::new("drafts");
    let e = p.env();
    let bytes = |s: &str| Bytes::from_slice(e, s.as_bytes());
    for (x, y, z, t) in [
        (0, 0, 0, 0),
        (1 << 55, -(1 << 55), (1 << 64) + 1, -1),
        (u64::MAX, i64::MIN, u128::MAX, i128::MIN),
        (40, i64::MAX, 17, i128::MAX),
    ] {
        p.returns(
            "display",
            (x, y, z, t),
            bytes(&format!("{x}|{y:?}|{z}|{t:?}")),
        );
    }
    p.returns("wide_vec", (Vec::<u64>::new(e),), bytes("Vec()"));
    p.returns("wide_map", (Map::<u64, i64>::new(e),), bytes("Map()"));
    let words: Vec<Val> = (7u64, false, u64::MAX).into_val(e);
    p.returns(
        "wide_vec",
        (words,),
        bytes("Vec(Ok(7), Err(Error(Value, UnexpectedType)), Ok(18446744073709551615))"),
    );
    let mut data = Map::<Val, Val>::new(e);
    data.set(false.into_val(e), 9i64.into_val(e));
    data.set(2u64.into_val(e), 42i64.into_val(e));
    data.set(4u64.into_val(e), true.into_val(e));
    data.set(u64::MAX.into_val(e), i64::MIN.into_val(e));
    p.returns("wide_map",(data,),bytes("Map(Err(ConversionError), Ok((2, 42)), Err(ConversionError), Ok((18446744073709551615, -9223372036854775808)))"));
}

#[test]
fn ordered_arguments_keep_the_guest_relative_handle_across_chunks() {
    use soroban_sdk::{IntoVal, Val, Vec};
    let p = Pair::new("drafts");
    let e = p.env();
    for n in [0, 1, 2, 63, 64, 65, 128, 129, 257] {
        let mut args = Vec::<Val>::new(e);
        let mut expected = std::vec::Vec::new();
        let mut handle = 0;
        for i in 0..n {
            if i % 2 == 0 {
                args.push_back(Bytes::from_slice(e, &[i as u8]).into_val(e));
                handle += 2;
                expected.push(format!("Ok(Bytes(obj#{handle}))"));
            } else {
                args.push_back((i as u32).into_val(e));
                expected.push(format!("Ok(U32({i}))"));
            }
        }
        let text = format!("Vec({})", expected.join(", "));
        p.returns("arguments", (args,), Bytes::from_slice(e, text.as_bytes()));
    }
}

#[test]
fn template_order_and_prefixes_preserve_the_numbers_printed_by_the_sdk() {
    use soroban_sdk::{auth::ContractContext, IntoVal, Symbol, Val, Vec};
    let p = Pair::new("drafts");
    let e = p.env();
    let first: Vec<Val> = (7u32, p.rust.address.clone()).into_val(e);
    let second: Vec<Val> = (Bytes::new(e),).into_val(e);
    let expected =
        "#4 Vec(Ok(Bytes(obj#4))) + Vec(Ok(U32(7)), Ok(Address(obj#6))) + Vec(Ok(Bytes(obj#8)))";
    p.returns(
        "batches",
        (first, second.clone(), 4u32),
        Bytes::from_slice(e, expected.as_bytes()),
    );
    let context = ContractContext {
        contract: p.rust.address.clone(),
        fn_name: Symbol::new(e, "open"),
        args: second,
    };
    let expected = "Confirm ContractContext { contract: Address(..), fn_name: Symbol(..), args: Vec(Ok(Bytes(obj#6))) }";
    p.returns(
        "preview",
        (context,),
        Bytes::from_slice(e, expected.as_bytes()),
    );
}

#[test]
fn mixed_authorization_and_raw_lists_read_each_display_position_once() {
    use soroban_sdk::{auth::ContractContext, IntoVal, Map, Symbol, Val, Vec};
    let p = Pair::new("drafts");
    let e = p.env();
    let args: Vec<Val> = (Bytes::new(e),).into_val(e);
    let context = ContractContext {
        contract: p.rust.address.clone(),
        fn_name: Symbol::new(e, "open"),
        args: args.clone(),
    };
    let expected = concat!(
        "A=ContractContext { contract: Address(..), fn_name: Symbol(..), args: Vec(Ok(Bytes(obj#8))) }",
        " X=Vec(Ok(Bytes(obj#10)))",
        " B=ContractContext { contract: Address(..), fn_name: Symbol(..), args: Vec(Ok(Bytes(obj#12))) }"
    );
    p.returns(
        "combined",
        (context, args.clone()),
        Bytes::from_slice(e, expected.as_bytes()),
    );
    // The address is redacted in Debug output but must still decode.
    let mut invalid = Map::<Symbol, Val>::new(e);
    invalid.set(Symbol::new(e, "args"), args.into_val(e));
    invalid.set(Symbol::new(e, "contract"), false.into_val(e));
    invalid.set(
        Symbol::new(e, "fn_name"),
        Symbol::new(e, "open").into_val(e),
    );
    p.rejects("combined", (invalid, args));
}
