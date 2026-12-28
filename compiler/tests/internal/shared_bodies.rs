use super::*;

#[test]
fn public_proof_selection_keeps_distinct_rules_for_a_single_shared_body() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn first(n:u32)->u32 ensures { result == n } { n }
#[contract] pub fn second(m:u32)->u32 ensures { result == m } { m }"#;
    let program = crate::soroban::build(source).unwrap();
    let (bytes, layout) = encode(&program).unwrap();
    assert_eq!(layout.body_for_method, [0, 0]);
    let original = crate::compile(source, true).unwrap();
    original
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap();

    // Only the second rule changes. Both the interface and executable
    // code are identical, so looking up proofs by function index would
    // incorrectly reuse the first entry's proof for the second one.
    let wrong = source.replace("result == m", "result != m");
    let first = crate::compile_function(&wrong, "first").unwrap();
    let second = crate::compile_function(&wrong, "second").unwrap();
    assert_eq!(bytes, first.wasm);
    assert_eq!(bytes, second.wasm);
    first
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap();
    let err = second
        .checks
        .unwrap()
        .verify_wasm(&bytes, None, None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn arity_private_boundaries_and_local_declarations_remain_distinct() {
    let mut methods = Bodies::default();
    for (name, arity, locals) in [
        (Some("first"), 0, 0),
        (Some("arg"), 1, 0),
        (None, 0, 0),
        (Some("same"), 0, 0),
        (Some("local"), 0, 1),
        (Some("again"), 1, 0),
    ] {
        let mut f = w::Function::new_with_locals_types(vec![I64; locals]);
        f.instruction(&I::I64Const(2)).instruction(&I::End);
        methods.add(name, arity, f);
    }
    let mut layout = Layout::default();
    let mut signatures = vec![];
    let mut functions = w::FunctionSection::new();
    let mut code = w::CodeSection::new();
    let exports = methods.write(
        &mut layout,
        &[],
        |n| {
            signatures.push(n);
            n as u32
        },
        &mut functions,
        &mut code,
    );
    assert_eq!(layout.body_for_method, [0, 1, 2, 0, 3, 1]);
    assert_eq!(signatures, [0, 1, 0, 0]);
    assert_eq!(functions.len(), 4);
    assert_eq!(code.len(), 4);
    assert_eq!(exports.len(), 5);
}

#[test]
fn a_shared_void_encoding_replays_each_typed_site_and_discard() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn count()->Option<u32>{ None }
#[contract] pub fn flag()->Option<bool>{ None }
#[contract] pub fn clear(){ 0u32; }"#,
    )
    .unwrap();
    let source = p.methods.clone();
    assert_ne!(source[0].code, source[1].code);
    let (bytes, layout) = encode(&p).unwrap();
    assert_eq!(layout.body_for_method, [0, 0, 0]);
    assert_eq!(layout.sites.len(), 3);
    let clear = source.iter().position(|f| f.name == "clear").unwrap();
    assert!(layout.sites[clear]
        .iter()
        .any(|site| matches!(site.action, Action::Fold(Fold::Constant(_)))));
    lift::decode(&mut p, &bytes).unwrap();
    for (method, original) in p.methods.iter().zip(&source) {
        assert_eq!(method.code, original.code, "{}", original.name);
    }
}

#[test]
fn forward_and_backward_calls_recover_the_logical_target_of_each_shared_body() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn alpha()->u32{42}
#[contract] pub fn beta()->u32{42}
#[contract] pub fn east()->u32{42}
#[contract] pub fn west()->u32{42}
#[contract] pub fn choose(x:bool)->u32{if x {east()} else {west()}}
#[contract] pub fn tail()->u32{42}
#[contract] pub fn alias()->u32{42}
#[contract] pub fn repeat(x:bool)->u32{if x {east()} else {west()}}
#[contract] pub fn another(x:bool)->u32{if x {east()} else {west()}}"#,
    )
    .unwrap();
    // Both targets share their physical body with alpha. All three
    // callers share another body, even across the forward reference.
    // Replay must recover east and west individually.
    let order = [
        "alpha", "beta", "choose", "east", "west", "tail", "alias", "repeat", "another",
    ];
    p.methods
        .sort_by_key(|m| order.iter().position(|&name| m.name == name).unwrap());
    let source = p.methods.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert_eq!(layout.body_for_method, [0, 0, 1, 0, 0, 0, 0, 1, 1]);
    lift::decode(&mut p, &bytes).unwrap();
    for (method, original) in p.methods.iter().zip(&source) {
        assert_eq!(method.code, original.code, "{}", original.name);
    }
}

#[test]
fn direct_calls_shrinking_across_a_leb_boundary_move_subsequent_sites_exactly() {
    let mut f = w::Function::new([]);
    let mut sites = vec![];
    for target in [3usize, 0, 2] {
        sites.push(Site {
            at: f.byte_len(),
            action: Action::Invoke(target),
        });
        f.instruction(&I::Call(127 + target as u32));
        sites.push(Site {
            at: f.byte_len(),
            action: Action::Fold(Fold::Pass(0)),
        });
        f.instruction(&I::Drop);
    }
    f.instruction(&I::I64Const(2)).instruction(&I::End);
    let mut body = BodyBytes {
        export: Some("caller"),
        arity: 0,
        bytes: f.into_raw_body(),
    };
    body.relocate(127, &[0, 1, 0, 0], &mut sites);
    assert_eq!(
        sites.iter().map(|s| s.at).collect::<Vec<_>>(),
        [1, 3, 4, 6, 7, 9]
    );
    assert_eq!(
        body.bytes,
        [0, 0x10, 127, 0x1a, 0x10, 127, 0x1a, 0x10, 127, 0x1a, 0x42, 2, 0x0b]
    );
}
