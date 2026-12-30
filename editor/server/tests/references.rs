//! Additional language coverage through the public LSP protocol.
mod support;
use serde_json::json;
use support::*;

fn help(text: &str, needle: &str) -> String {
    let mut server = ready();
    open(&mut server, text);
    let reply = request(&mut server, "textDocument/hover", at(text, needle));
    reply["contents"]["value"]
        .as_str()
        .unwrap_or_else(|| panic!("no hover for {needle} in {text}"))
        .to_owned()
}

#[test]
fn fields_on_an_imported_record_explain_the_unresolved_interface() {
    let source = include_str!("../../../compiler/tests/parity/files/desk.rt");
    for (needle, field) in [("local ==", "local"), ("remote:", "remote")] {
        let hint = help(source, needle);
        assert!(hint.contains(&format!("Quote.{field}")));
        assert!(hint.contains("rates::Quote") && hint.contains("Verify Current Contract"));
    }

    // A colon inside parentheses is not a record field.
    let incomplete = source.replace("local: n,", "Quote(|missing_arg: n),");
    assert!(cursor(&mut ready(), &incomplete, "textDocument/hover").is_null());

    // A different module with a similar name does not supply this interface.
    let other = source.replace("use rates::Quote;", "use other::Quote;");
    assert!(cursor(
        &mut ready(),
        &other.replace("remote:", "|remote:"),
        "textDocument/hover"
    )
    .is_null());
}

#[test]
fn characters_infer_the_receiver_of_the_next_method() {
    let text = "fn pick(n:u32) { let c = char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER); c.is_alphabetic() }";
    assert!(help(text, "from_u32").contains("Option<char>"));
    assert!(help(text, "unwrap_or").contains("default: char"));
    assert!(help(text, "REPLACEMENT").contains("U+FFFD"));
    let description = help(text, "is_alphabetic");
    assert!(description.contains("char::is_alphabetic"));
    assert!(!description.contains("soroban_sdk"));
    assert!(help("fn width() { usize::BITS }", "BITS").contains("const BITS: u32 = 32"));
}

#[test]
fn source_symbols_take_precedence_over_library_candidates() {
    let source = "struct Row { id: u32 } impl Row { fn count_ones(&self) -> u32 { self.id } } fn f(x: Row){ x.count_ones(); }";
    assert!(help(source, "count_ones();").contains("fn count_ones(&self) -> u32"));
    assert!(help(source, "id } }").contains("id: u32"));
    for source in [
        "fn f(e:Env){ e.Add|ress }",
        "fn f(){ other::E|nv }",
        "fn f(){ unknown |name }",
        "fn f(){ u32::not_a|_method() }",
        "#[contractargs(unkn|own = false)] trait A {}",
    ] {
        assert!(
            cursor(&mut ready(), source, "textDocument/hover").is_null(),
            "{source}"
        );
    }
}

#[test]
fn scoped_parameters_include_typed_closure_results_and_guarded_dispatch() {
    let text = "fn f(c:u32) { values.try_fold(0, |n, c| -> Result<u32, Error> { Ok(c + n) }); c }";
    assert!(help(text, "c + n").contains("pattern binding c"));
    assert!(help(text, "c }").contains("c:u32"));
    let text = "fn f(g:Option<u32>) { let Some(x) = g else { return; }; match x { y @ 1..=7 if y < 3 => y, _ => 0 } }";
    assert!(help(text, "x { y").contains("x: u32"));
    assert!(help(text, "y < 3").contains("y: u32"));
    let text =
        "enum E { Row { code: u32 } } fn f(e:E) { if let E::Row {code: value} = e { value } }";
    assert!(help(text, "value }").contains("pattern binding value"));
}

#[test]
fn self_variant_construction_resolves_the_named_field_in_the_enum() {
    let text = "enum Receipt { Paid { amount: u32 } }\nimpl Receipt { fn paid(n: u32) -> Self { Self::Paid { amount: n } } }";
    assert!(help(text, "amount: n").contains("amount: u32"));
    let mut server = ready();
    open(&mut server, text);
    let field = request(
        &mut server,
        "textDocument/definition",
        at(text, "amount: n"),
    );
    assert_eq!(field["range"]["start"], at(text, "amount: u32")["position"]);
}

#[test]
fn incomplete_conditional_patterns_do_not_shadow_outer_bindings() {
    let text = "fn draft(limit: u32, next: Option<u32>) { if let Some(limit) = next; limit + 1 }";
    assert!(help(text, "limit + 1").contains("limit: u32"));
    assert!(cursor(
        &mut ready(),
        "fn draft(){ while let Some(item) = { |item } }",
        "textDocument/hover"
    )
    .is_null());
}

#[test]
fn contract_imports_do_not_claim_unrelated_calls_or_macro_arguments() {
    let header = r#"mod feed { soroban_sdk::contractimport!(file = "feed.wasm"); }"#;
    for body in [
        "fn read(env: Env) { env.unresolved_|quote(); }",
        "fn read() { Other::new().unresolved_|quote(); }",
        "fn read() { external!(unresolved_|quote); }",
    ] {
        assert!(
            cursor(
                &mut ready(),
                &format!("{header}\n{body}"),
                "textDocument/hover"
            )
            .is_null(),
            "{body}"
        );
    }
}

#[test]
fn incomplete_generics_cannot_swallow_the_next_function() {
    let text = "fn partial<T\nfn next(n:u32){ n }";
    assert!(help(text, "next").contains("fn next(n:u32)"));
    let text = "impl<T\nfn still_here() {}";
    assert!(help(text, "still_here").contains("fn still_here()"));
    let text = "struct Incomplete<T; fn sound() {}";
    assert!(help(text, "sound").contains("fn sound()"));
    let text =
        "fn wrap<F: Fn(u32) -> u32, const N: usize>(f: F) -> u32 where F: Copy { f(N as u32) }";
    assert!(help(text, "f(N").contains("f: F"));
    assert!(help(text, "N as").contains("const N: usize"));
    assert!(help(text, "F: Copy").contains("type F: Fn(u32) -> u32"));
}

#[test]
fn rule_names_can_still_be_parameter_names() {
    let text = "fn check(apply: bool, n: u32) -> u32\n ensures { result == if apply { n } else { 0 } }\n{ if apply { n } else { 0 } }";
    assert!(help(text, "n } else").contains("n: u32"));
    let mut server = ready();
    open(&mut server, "#[contractimpl] impl Token for Credits {\n#[view] fn read(\n x: u32) -> u32\n ensures { result == x }\n{ x }\n}");
    let response = request(
        &mut server,
        "rattle/specifications",
        json!({"textDocument":{"uri":URI}}),
    );
    assert_eq!(response["hints"][0]["header"], json!([1, 2]));
}

#[test]
fn aliases_and_macro_expansions_keep_their_origin() {
    assert!(help("fn f(text: alloc::string::String) {}", "String").contains("guest allocator"));
    let text =
        "use alloc::vec::Vec as Buffer; fn f(x:Buffer<u32>){ x.into_iter().filter(|n| *n > 0); }";
    assert!(help(text, "Buffer<").contains("use alloc::vec::Vec as Buffer"));
    assert!(help(text, "filter").contains("Iterator::filter"));
    let text = "macro_rules! bind { ($item:ident) => { fn $item() {} }; } bind!(notice); fn f(){ notice(); }";
    assert!(help(text, "ident").contains("identifier"));
    assert!(help(text, "notice();").contains("bind!"));
}

#[test]
fn generated_builders_and_extended_clients_do_not_share_their_names() {
    let source = r#"
        #[contractargs(name = "ReadArgs")]
        #[contractclient(name = "ReadClient")]
        trait Query { fn read(n:u32) -> u32; }
        #[contractclient(name = "ReadClient", impl_only = true)]
        trait More { fn list(e: Env) -> u32; }
        fn check(c:ReadClient) { let _ = ReadArgs::read(&1); c.try_list(); }
    "#;
    assert!(help(source, "ReadArgs::").contains("argument builder"));
    assert!(help(source, "try_list").contains("Result<Result<u32, ConversionError>"));
}

#[test]
fn sdk_specs_describe_encoding_and_low_level_values_keep_their_types() {
    let source = "fn f(){ TokenFnSpec::spec_xdr_balance(); Val::from_u32(1); }";
    let spec = help(source, "spec_xdr_balance");
    assert!(spec.contains("pub const fn spec_xdr_balance() -> [u8;"));
    assert!(spec.contains("without invoking"));
    let val = help(source, "from_u32");
    assert!(val.contains("U32Val") && !val.contains("U256"));
    assert!(help("fn f(e: Env){e.crypto_hazmat()}", "crypto_hazmat").contains("CryptoHazmat"));
}

#[test]
fn reference_notes_are_attached_only_to_member_access() {
    for (name, fragment) in [
        ("data", "payload"),
        ("remainder", "complete chunks"),
        ("clone", "Clone"),
        ("cmp", "ordering"),
        ("to_xdr", "XDR bytes"),
        ("unwrap_optimized", "Failure traps"),
        ("spec_xdr", "contract specification"),
        ("spec_xdr_for_invoice", "entry point"),
        ("default", "default value"),
        ("from_val", "Soroban environment"),
        ("try_into_val", "conversion error"),
        ("try_from", "conversion error"),
        ("from_xdr", "Decode XDR"),
        ("into_iter", "iterator"),
        ("expect_optimized", "Failure traps"),
        ("unwrap_infallible", "uninhabited"),
        ("unwrapped", "trapping"),
        ("cast_const", "pointer"),
        ("borrow", "Borrow"),
        ("clamp", "bounds"),
        ("is_null", "null"),
        ("extend", "Append"),
        ("get_ref", "shared reference"),
        ("into_val", "Soroban environment"),
    ] {
        let text = format!("fn f(){{ source().{name}() }}");
        assert!(help(&text, name).contains(fragment), "{name}");
    }
    assert!(cursor(&mut ready(), "fn f(){ |get_ref }", "textDocument/hover").is_null());
}
