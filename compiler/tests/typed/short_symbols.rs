//! The hidden, deprecated Symbol::short const fn never creates an object.
use crate::{compile_unverified, contract, diagnostic, model, proof_error};
use soroban_env_common::{Symbol, Tag};
use wasmi::{Caller, Engine, Linker, Module, Store, TrapCode};

fn wasm(body: &str) -> Vec<u8> {
    compile_unverified(&contract(body)).unwrap().wasm
}

#[test]
fn const_short_symbols_use_the_same_immediates_as_the_literal_macro() {
    for name in ["", "_", "aZ09_Az19"] {
        let source = format!(
            r#"use soroban_sdk::Symbol as Key;
            const LABEL: &str = "{name}";
            const KEY: Key = Key::short(LABEL);
            #[contract] pub fn key() -> Symbol {{ KEY }}"#
        );
        let baseline =
            wasm(&source.replace("Key::short(LABEL)", &format!(r#"symbol_short!("{name}")"#)));
        assert_eq!(wasm(&source), baseline);
        assert_eq!(
            wasm(&source.replace(
                "Key::short(LABEL)",
                &format!(r#"soroban_sdk::Symbol::short("{name}")"#)
            )),
            baseline
        );
    }
    for name in ["0123456789", "!", "é"] {
        let msg = diagnostic(&format!(
            r#"const BAD: Symbol = Symbol::short("{name}");
               #[contract] pub fn bad() -> Symbol {{ BAD }}"#
        ));
        assert!(msg.contains("invalid Symbol::short constant"), "{msg}");
    }
}

#[test]
fn a_short_name_checks_the_length_of_the_slice_and_preserves_the_val() {
    let source = r#"#[contract] pub fn prefix(n:u32)->(Symbol,bool)
        reads {}
        requires { n <= 9 }
        traps_if { n > 9 }
        ensures { result.0.len() == n }
        ensures { !result.1 }
    {
        let alphabet = "_09AZaz_10";
        let name = &alphabet[..n as usize];
        let key = Symbol::short(name);
        (key, key.to_val().is_object())
    }"#;
    model(source);
    for wrong in [
        source.replace("== n", "< n"),
        source.replace("!result.1", "result.1"),
        source.replace("traps_if { n > 9 }", "traps_if { n >= 9 }"),
    ] {
        assert!(!proof_error(&wrong).is_empty());
    }
}

#[test]
fn four_printable_bytes_supply_a_witness_but_do_not_limit_the_proof() {
    let source = r#"#[contract] pub fn read(n:u32) -> Symbol
        reads {}
        ensures { result.len() == 4 }
    {
        let raw = n.to_be_bytes();
        Symbol::short(str::from_utf8(&raw).unwrap())
    }"#;
    model(source);
    // The printable witness 0x30303030 satisfies this claim. A different
    // word must still disprove it in the unrestricted verification query.
    let wrong = source.replace("result.len() == 4", "n != 0x415f3039u32");
    assert!(proof_error(&wrong).contains("ensures"));
}

#[test]
fn invalid_runtime_literals_trap_only_when_selected() {
    let source = r#"#[contract] pub fn choose(bad:bool)->Symbol
        reads {}
        traps_if { bad }
        ensures { result == symbol_short!("ok") }
    {
        if bad { Symbol::short("invalid") } else { Symbol::short("ok") }
    }"#;
    for text in ["!", "é", "0123456789"] {
        let body = source.replace("invalid", text);
        model(&body);
        assert!(!proof_error(&body.replace("traps_if { bad }", "traps_if { !bad }")).is_empty());
    }
}

#[test]
fn borrowed_text_is_evaluated_once_and_round_trips_through_val() {
    let body = r#"#[contract] pub fn once(e:Env)->bool reads {} ensures { result } {
        let mut count = 0u32;
        let sym = Symbol::short({ count += 1; "a_B" });
        let value = sym.to_val();
        let back = Symbol::from_val(&e, &value);
        count == 1 && back == symbol_short!("a_B") && !value.is_object()
    }"#;
    model(body);
    assert!(!proof_error(&body.replace("count == 1", "count == 2")).is_empty());
    wasm(
        r#"extern crate alloc;
        use alloc::string::String as Text;
        #[contract] pub fn read(n:u32) -> Symbol {
            let raw=n.to_be_bytes();
            let text=str::from_utf8(&raw).unwrap();
            let owned=Text::from(text);
            Symbol::short(&owned)
        }"#,
    );
}

#[test]
fn short_only_accepts_one_rust_string_slice() {
    for (args, expected) in [
        ("", "expects 1"),
        (r#"&e,"ok""#, "expects 1"),
        ("3u32", "borrowed str"),
        (r#"b"abc""#, "borrowed str"),
        (r#"symbol_short!("k")"#, "borrowed str"),
        (r#"String::from_str(&e,"abc")"#, "borrowed str"),
    ] {
        let why = diagnostic(&format!(
            "#[contract] pub fn bad(e:Env)->Symbol {{ Symbol::short({args}) }}"
        ));
        assert!(why.contains(expected), "{args}: {why}");
    }
}

fn offset(n: i64) -> usize {
    assert_eq!(n as u32, Tag::U32Val as u32);
    (n as u64 >> 32) as usize
}

#[test]
fn emitted_encoder_never_delegates_a_bad_short_symbol_to_the_host() {
    const HANDLE: i64 = Tag::BytesObject as i64;
    let alphabet = "_09AZaz_1";
    let mut samples: Vec<_> = (0..=9).map(|n| &alphabet[..n]).collect();
    samples.extend([
        "0123456789",
        "012345678901234567890123456789012",
        "A!Z",
        "é",
        "\0",
    ]);
    let mut body = String::new();
    for (i, text) in samples.iter().enumerate() {
        use std::fmt::Write;
        writeln!(
            body,
            "#[contract] pub fn s{i}()->Symbol {{ let s={text:?}; Symbol::short(s) }}"
        )
        .unwrap();
    }
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm(&body)[..]).unwrap();
    let mut store = Store::new(&engine, Vec::<u8>::new());
    let mut linker = Linker::new(&engine);
    // Link only byte storage and access. In particular, a host symbol
    // constructor would have a different failure status and cannot link.
    linker
        .func_wrap(
            "b",
            "3",
            |mut c: Caller<'_, Vec<u8>>, pos: i64, len: i64| {
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                let mut bytes = vec![0; offset(len)];
                mem.read(&c, offset(pos), &mut bytes).unwrap();
                *c.data_mut() = bytes;
                HANDLE
            },
        )
        .unwrap();
    linker
        .func_wrap("b", "8", |c: Caller<'_, Vec<u8>>, handle: i64| {
            assert_eq!(handle, HANDLE);
            ((c.data().len() as i64) << 32) | Tag::U32Val as i64
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "1",
            |mut c: Caller<'_, Vec<u8>>, handle: i64, start: i64, pos: i64, len: i64| {
                assert_eq!(handle, HANDLE);
                assert_eq!(offset(start), 0);
                let bytes = c.data().clone();
                assert_eq!(offset(len), bytes.len());
                assert!(bytes.len() <= 9);
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.write(&mut c, offset(pos), &bytes).unwrap();
                Tag::Void as i64
            },
        )
        .unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    for (i, text) in samples.iter().enumerate() {
        let run = instance
            .get_typed_func::<(), i64>(&store, &format!("s{i}"))
            .unwrap();
        let result = run.call(&mut store, ());
        match Symbol::try_from_small_bytes(text.as_bytes()) {
            Ok(symbol) => assert_eq!(result.unwrap() as u64, symbol.as_val().get_payload()),
            Err(_) => assert_eq!(
                result.unwrap_err().as_trap_code(),
                Some(TrapCode::UnreachableCodeReached)
            ),
        }
    }
}
