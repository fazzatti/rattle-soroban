use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;

#[test]
fn scalar_holes_and_digits_observe_rust_radix_rules() {
    model(
        r#"#[contract]pub fn run(n:u32)->bool
        ensures{ result == (n<=0x10ffff && (n<0xd800 || n>0xdfff)) }
        { char::from_u32(n).is_some() }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool
        traps_if{n>36} ensures{result}{
        let zero=char::from_digit(0,n);
        let last=char::from_digit(35,n);
        zero.is_some()==(n>0)&&zero.unwrap_or('0')=='0' &&
        last.is_some()==(n==36)&&last.unwrap_or('z')=='z'
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool
        traps_if{n<2 || n>36} ensures{result}{
            'a'.is_digit(n)==(n>10) && 'A'.to_digit(n).unwrap_or(10)==10 &&
            '1'.to_digit(n)==Some(1) && !'π'.is_digit(n)
    }"#,
    );
    assert!(proof_error(
        "#[contract]pub fn run()->bool ensures{result}{'f'.to_digit(15).is_some()}"
    )
    .contains("run"));
}

#[test]
fn character_locals_keep_their_own_type_and_do_not_escape() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut c:char=b'a' as char;
        c.make_ascii_uppercase();
        let same=c.eq_ignore_ascii_case(&'a') && c=='A' && c<'a';
        c.make_ascii_lowercase();
        let d=char::from(b'b');
        same && c=='a' && d.to_ascii_uppercase()=='B' && d.to_ascii_lowercase()=='b' &&
        u32::from(d)==98 && d as u8==98 && char::is_ascii(&d) && !'À'.is_ascii_lowercase() &&
        char::MIN as u32==0 && char::MAX as u32==0x10ffff &&
        char::REPLACEMENT_CHARACTER as u32==0xfffd &&
        char::MAX_LEN_UTF8==4 && char::MAX_LEN_UTF16==2
    }"#,
    );
    for (body, word) in [
        (
            "#[contract]pub fn run(c:char)->u32 {c as u32}",
            "char is local",
        ),
        ("#[contract]pub fn run()->char {'✓'}", "char is local"),
        (
            "#[contract]pub fn run()->u32 {(0xDFFFu32 as char) as u32}",
            "invalid conversion",
        ),
        (
            "#[contract]pub fn run()->bool {char::from_digit()}",
            "char function",
        ),
        (
            "#[contract]pub fn run()->bool {'X'.is_ascii_snow()}",
            "char predicate",
        ),
        (
            "#[contract]pub fn run()->bool {'X'.is_uppercase(1)}",
            "char method",
        ),
        (
            "#[contract]pub fn run()->bool {1u32.to_uppercase().next().is_none()}",
            "needs a char",
        ),
    ] {
        let v = diagnostic(body);
        assert!(v.contains(word), "{body}: {v}");
    }
}

#[test]
fn unicode_constant_mapping_and_escapes_match_the_pinned_tables() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        '雪'.is_alphabetic() && 'Ⅷ'.is_numeric() && 'Ä'.is_uppercase() && 'π'.is_lowercase() &&
        '\u{2007}'.is_whitespace() && '\u{7f}'.is_control() && '日'.is_alphanumeric() &&
        '🪐'.len_utf8()==4 && '🪐'.len_utf16()==2 &&
        'a'.to_uppercase().next()==Some('A') &&
        'ß'.to_uppercase().nth(1)==Some('S') &&
        'İ'.to_lowercase().next_back()==Some('\u{307}') &&
        'Σ'.to_lowercase().count()==1 && 'a'.to_lowercase().next()==Some('a') &&
        'ﬃ'.to_uppercase().nth(2)==Some('I')
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        '\n'.escape_debug().next_back()==Some('n') &&
        '\0'.escape_debug().nth(1)==Some('0') && 'ß'.escape_default().nth(4)==Some('f') &&
        'x'.escape_unicode().nth(2)==Some('{') && '\u{301}'.escape_debug().nth(1)==Some('u') &&
        '𐀀'.escape_unicode().last()==Some('}') && 'ç'.escape_debug().count()==1
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool ensures{result}{
        let c=char::from_u32(n).unwrap_or('?');
        c.to_uppercase().count()<=3 && c.is_whitespace()==c.is_whitespace() &&
        (c.to_lowercase().next().unwrap() as u32)<=0x10ffff
    }"#,
    );
}

fn word(n: u32) -> i64 {
    (i64::from(n) << 32) | 4
}

#[test]
fn unicode_digit_boundaries_keep_plain_short_and_indexed_escape_forms() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
            '\0'.escape_unicode().count()==5 && '\u{f}'.escape_unicode().nth(3)==Some('f') &&
            '\u{10}'.escape_unicode().count()==6 && '\u{ff}'.escape_unicode().nth(5)==Some('}') &&
            '\u{100}'.escape_unicode().count()==7 && '\u{fff}'.escape_unicode().nth(6)==Some('}') &&
            '\u{1000}'.escape_unicode().count()==8 && '\u{10000}'.escape_unicode().count()==9 &&
            '\u{100000}'.escape_unicode().count()==10 && char::MAX.escape_unicode().nth(8)==Some('f') &&
            char::MAX.escape_unicode().nth(10).is_none() && '\0'.escape_default().nth(1)==Some('u') &&
            '\r'.escape_default().nth(1)==Some('r') && 'x'.escape_default().nth(1).is_none()
        }"#,
    );
    let bad = r#"#[contract]pub fn run()->bool ensures{result}{
        '\u{af}'.escape_unicode().nth(4)==Some('e')
    }"#;
    assert!(proof_error(bad).contains("run"));
}

#[test]
fn emitted_character_adapters_work_over_misaligned_static_tables() {
    let body = r#"
    #[contract]pub fn flags(n:u32)->u32{
        let c=char::from_u32(n).unwrap();
        (c.is_uppercase() as u32)*4 + (c.is_whitespace() as u32)*2 + (c.is_numeric() as u32)
    }
    #[contract]pub fn upper(n:u32,i:u32)->u32 {
        char::from_u32(n).unwrap().to_uppercase().nth(i as usize).unwrap_or('?') as u32
    }
    #[contract]pub fn lower(n:u32,i:u32)->u32 {
        char::from_u32(n).unwrap().to_lowercase().nth(i as usize).unwrap_or('?') as u32
    }
    #[contract]pub fn escape(n:u32,i:u32)->u32 {
        char::from_u32(n).unwrap().escape_debug().nth(i as usize).unwrap_or('?') as u32
    }"#;
    let wasm = compile_unverified(&contract(body)).unwrap().wasm;
    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &wasm[..]).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let flags = instance
        .get_typed_func::<i64, i64>(&store, "flags")
        .unwrap();
    let fun = |s| {
        instance
            .get_typed_func::<(i64, i64), i64>(&store, s)
            .unwrap()
    };
    let (upper, lower, escape) = (fun("upper"), fun("lower"), fun("escape"));
    for c in [
        '\0',
        '\\',
        '\'',
        '\n',
        'A',
        'z',
        '0',
        '\u{7f}',
        'ß',
        'İ',
        'ǰ',
        '\u{301}',
        'π',
        '\u{2007}',
        'Ⅷ',
        'K',
        'ﬃ',
        '界',
        '\u{d7ff}',
        '\u{e000}',
        '𐀀',
        '𐐀',
        '👀',
        char::MAX,
    ] {
        let n = word(c as u32);
        let bits = u32::from(c.is_uppercase()) * 4
            + u32::from(c.is_whitespace()) * 2
            + u32::from(c.is_numeric());
        assert_eq!(flags.call(&mut store, n).unwrap(), word(bits), "{c:?}");
        for (fun, values) in [
            (upper, c.to_uppercase().collect::<Vec<_>>()),
            (lower, c.to_lowercase().collect()),
            (escape, c.escape_debug().collect()),
        ] {
            for (i, expect) in values.into_iter().chain(['?']).enumerate() {
                assert_eq!(
                    fun.call(&mut store, (n, word(i as u32))).unwrap(),
                    word(expect as u32),
                    "{c:?} {i}"
                );
            }
        }
    }
    for bad in [0xd800, 0xdfff, 0x110000, u32::MAX] {
        assert!(flags.call(&mut store, word(bad)).is_err())
    }
}

#[test]
fn utf_encoders_fill_only_the_prefix_and_return_a_live_reference() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut data=[42u8;7];
        let text:&mut str='🚀'.encode_utf8(&mut data[1..6]);
        let n=text.len();
        let mut units=[123u16;3];
        let utf16='🚀'.encode_utf16(&mut units);
        let upper=utf16[0];
        utf16[1]=0;
        n==4&&data[0]==42&&data[1]==0xf0&&data[2]==0x9f&&data[3]==0x9a&&
        data[4]==0x80&&data[5]==42&&upper==0xd83d&&units[1]==0&&units[2]==123
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut buf=[0u8;4];
        let a='a'.encode_utf8(&mut buf).len();
        let b='ç'.encode_utf8(&mut buf).as_bytes()[1];
        let c='雪'.encode_utf8(&mut buf).len();
        let mut w=[0u16;1];
        a==1&&b==167&&c==3&&'a'.encode_utf16(&mut w)[0]==97&&buf[3]==0
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->u32 traps_if {n<3||n>4} ensures{result==3}{
        let mut buf=[0u8;4];
        '雪'.encode_utf8(&mut buf[..n as usize]).len() as u32
    }"#,
    );
    for (body, msg) in [
        ("let mut d=[0u32;4];'a'.encode_utf8(&mut d);", "mutable U8"),
        ("let mut d=[0u8;4];'a'.encode_utf16(&mut d);", "mutable U16"),
        (
            "let mut d=[0u8;4];'a'.encode_utf8::<u8>(&mut d);",
            "inferred",
        ),
        (
            "let mut d=([0u8;4],1);'a'.encode_utf8(&mut d.0);",
            "mutable U8",
        ),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn run(){{ {body} }}"));
        assert!(err.contains(msg), "{err}");
    }
}

#[test]
fn decoding_units_preserves_a_non_low_surrogate_for_the_next_pull() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let codes=[0xd800u16,0xd83d,0xde80,0xdc00,0x41,0xdbff];
        let mut chars=char::decode_utf16(codes);
        chars.next().unwrap().unwrap_err().unpaired_surrogate()==0xd800 &&
        chars.next().unwrap().unwrap()=='🚀' &&
        chars.next().unwrap().unwrap_err().unpaired_surrogate()==0xdc00 &&
        chars.next().unwrap().unwrap()=='A' &&
        chars.next().unwrap().unwrap_err().unpaired_surrogate()==0xdbff &&
        chars.next().is_none()
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let units=[1u16,0xd800,0xdc00,0xfffd];
        let n=char::decode_utf16(units).size_hint();
        let mut visits=0u32;
        let scalar=char::decode_utf16(units.into_iter().map(|x|{visits+=1;x})).next().unwrap();
        n.0==2 && n.1==Some(4) && visits==1 && scalar.unwrap()=='\u{1}'&&
        char::decode_utf16(units).count()==3
    }"#,
    );
    for (expr, msg) in [
        ("char::decode_utf16([1u32]).count()", "expects u16"),
        (
            "char::decode_utf16([1u16]).rev().count()",
            "forward iterator",
        ),
    ] {
        let text = diagnostic(&format!("#[contract]pub fn run()->u32{{{expr} as u32}}"));
        assert!(text.contains(msg), "{text}");
    }
}

#[test]
fn a_successful_execution_cannot_invent_a_unicode_property() {
    let source = r#"
        #[contract] pub fn guarded(n:u32)->u32
            reads {} ensures { result==1 }
        {
            assert!(n==65);
            let c=char::from_u32(n).unwrap();
            assert!(c.is_numeric());
            1
        }"#;
    // A successful decimal digit needs the complete search, whereas a
    // derived A can be considered even by the first small input probe.
    model(&source.replace("n==65", "n==49"));
    model(&source.replace("is_numeric", "is_uppercase"));
    model(
        &source
            .replace("assert!(n==65);", "")
            .replace("is_numeric", "is_alphabetic"),
    );
    for candidate in [
        source.to_owned(),
        source
            .replace("n==65", "n==1")
            .replace("from_u32(n)", "from_u32(n+64)"),
        source.replace("n==65", "n==97").replace(
            "c.is_numeric()",
            "c.to_uppercase().next().unwrap().is_numeric()",
        ),
    ] {
        let error = proof_error(&candidate);
        assert!(error.contains("No successful execution"), "{error}");
    }
    // The concrete reachability probe must never restrict the separate
    // search for a counterexample to the postcondition.
    let changed = source
        .replace("n==65", "n==49")
        .replace("result==1", "result==2");
    let error = proof_error(&changed);
    assert!(error.contains("ensures"), "{error}");
}
