//! Exercise the typed fold, its Wasm boundary and the canonical replay.
use super::*;
use crate::soroban::{backend, host};
use wasmi::{Caller, Engine, Linker, Module, Store};
use Step::{Get, Set};

fn contract(methods: &str) -> String {
    format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract,contractimpl,Bytes,Env,String}};
        #[contract] pub struct Strings;
        #[contractimpl] impl Strings {{ {methods} }}"#
    )
}

const METHODS: &str = r#"
    pub fn anchor(e:Env)->String { String::from_str(&e, "label") }
    pub fn direct(e:Env)->String { String::from_bytes(&e, b"\x80\xfe") }
    pub fn empty(e:Env)->String { String::from_bytes(&e, b"") }
    pub fn named(e:Env)->String {
        let data: &[u8] = b"\xff\0";
        String::from_bytes(&e, data)
    }
    pub fn text(e:Env)->String {
        let label = "crème";
        String::from_str(&e, label)
    }
"#;

#[test]
fn only_the_existing_string_constructor_receives_each_original_octet() {
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        let mut p = crate::soroban::build(&contract(METHODS)).unwrap();
        p.defs.optimization = goal;
        super::super::simplify(&mut p);
        backend::forward_rows(&mut p);
        let original = p.methods.clone();
        let wasm = backend::emit(&p).unwrap();
        backend::decode(&mut p, &wasm).unwrap();
        for (m, before) in p.methods.iter().zip(original) {
            assert_eq!(m.code, before.code);
        }
        let engine = Engine::default();
        let module = Module::new(&engine, &wasm[..]).unwrap();
        let mut linker = Linker::new(&engine);
        let (_, ns, field, ..) = *host::get("string_new_from_linear_memory").unwrap();
        linker
            .func_wrap(
                ns,
                field,
                |mut c: Caller<'_, Vec<Vec<u8>>>, at: i64, n: i64| {
                    assert_eq!(at as u32, 4);
                    assert_eq!(n as u32, 4);
                    let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                    let mut data = vec![0; (n as u64 >> 32) as usize];
                    memory
                        .read(&c, (at as u64 >> 32) as usize, &mut data)
                        .unwrap();
                    c.data_mut().push(data);
                    73_i64
                },
            )
            .unwrap();
        let mut store = Store::new(&engine, vec![]);
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        for (name, bytes) in [
            ("anchor", b"label".as_slice()),
            ("direct", b"\x80\xfe"),
            ("empty", b""),
            ("named", b"\xff\0"),
            ("text", "crème".as_bytes()),
        ] {
            let f = instance.get_typed_func::<(), i64>(&store, name).unwrap();
            assert_eq!(f.call(&mut store, ()).unwrap(), 73);
            assert_eq!(store.data().as_slice(), &[bytes.to_vec()]);
            store.data_mut().clear();
        }
        // Re-emit with just one altered literal. The check does not assume
        // whether constants reside in a data segment or a page initializer.
        let method = p.methods.iter_mut().find(|m| m.name == "direct").unwrap();
        let literal = method
            .code
            .iter_mut()
            .find_map(|s| match s {
                Step::Call(Call {
                    op: Op::Data(bytes),
                    ret: Ty::String,
                    ..
                }) => Some(bytes),
                _ => None,
            })
            .unwrap();
        literal[0] ^= 1;
        let changed = backend::emit(&p).unwrap();
        assert_ne!(changed, wasm);
        assert!(backend::decode(&mut p, &wasm).is_err());
    }
}

#[test]
fn verified_claims_still_depend_on_the_bytes() {
    let source = contract(
        r#"
        pub fn anchor(e:Env)->String reads {} { String::from_str(&e,"label") }
        pub fn read(e:Env)->String
            reads {}
            ensures { result.len() == 2 }
        { String::from_bytes(&e,b"\xff\0") }
    "#,
    );
    let compiled = crate::compile(&source, true).unwrap();
    assert_eq!(
        compiled.wasm,
        crate::compile_unverified(&source).unwrap().wasm
    );
    compiled
        .checks
        .unwrap()
        .verify_wasm(&compiled.wasm, None, None)
        .unwrap();
    let bad = crate::compile(&source.replace("== 2", "== 1"), true).unwrap();
    let err = bad
        .checks
        .unwrap()
        .verify_wasm(&bad.wasm, None, None)
        .unwrap_err();
    assert!(err.to_string().contains("ensures"), "{err}");
}

#[test]
fn missing_constructor_or_observable_handles_keep_the_byte_object() {
    for methods in [
        r#"pub fn run(e:Env)->String { String::from_bytes(&e,b"a") }"#,
        r#"
            pub fn anchor(e:Env)->String { String::from_str(&e,"label") }
            pub fn run(e:Env)->(String,u64) {
                let before = Bytes::new(&e).to_val().get_payload();
                let text = String::from_bytes(&e,b"a");
                (text,Bytes::new(&e).to_val().get_payload()-before)
            }
        "#,
    ] {
        let mut p = crate::soroban::build(&contract(methods)).unwrap();
        super::super::simplify(&mut p);
        let code = &p.methods.iter().find(|m| m.name == "run").unwrap().code;
        assert!(code.iter().any(|s| conversion(s).is_some()), "{code:?}");
    }
}

#[test]
fn raw_guest_addresses_pin_the_data_layout_for_all_methods() {
    let mut p = crate::soroban::build(&contract(METHODS)).unwrap();
    assert!(eligible(&p));
    let load = call(
        Op::Host("bytes_new_from_linear_memory".into()),
        vec![Ty::U32, Ty::U32],
        Ty::Bytes,
    );
    p.methods[0]
        .code
        .push(Step::Block(vec![Step::If(vec![], vec![load])]));
    assert!(!eligible(&p));
}

fn call(op: Op, args: Vec<Ty>, ret: Ty) -> Step {
    Step::Call(Call { op, args, ret })
}

fn data(ty: Ty) -> Step {
    call(Op::Data(vec![255, 0]), vec![], ty)
}

fn convert(ty: Ty) -> Step {
    call(Op::Host("bytes_to_string".into()), vec![ty], Ty::String)
}

fn fold(code: Code, argc: usize) -> Code {
    let mut m = Method {
        name: "text".into(),
        code,
        locals: vec![Ty::Bytes],
        rules: vec![],
        iteration: None,
        sum_source: None,
    };
    let mut writes = [0];
    let mut reads = [0];
    assert!(count(&m.code, &mut writes, &mut reads));
    rewrite(&mut m, argc, &mut writes, &mut reads);
    let mut after_writes = [0];
    let mut after_reads = [0];
    assert!(count(&m.code, &mut after_writes, &mut after_reads));
    assert_eq!((writes, reads), (after_writes, after_reads));
    m.code
}

#[test]
fn disjoint_folds_preserve_an_intervening_effect_and_following_steps() {
    let effect = Step::Invoke("effect".into());
    let code = vec![
        data(Ty::Bytes),
        Set(0),
        effect.clone(),
        Step::Drop,
        data(Ty::BytesN(2)),
        convert(Ty::BytesN(2)),
        Step::Drop,
        Get(0),
        convert(Ty::Bytes),
        Step::Return,
    ];
    assert_eq!(
        fold(code, 0),
        vec![
            effect,
            Step::Drop,
            data(Ty::String),
            Step::Drop,
            data(Ty::String),
            Step::Return,
        ]
    );
}

#[test]
fn effectful_or_ambiguous_inputs_never_fold() {
    let bytes = data(Ty::Bytes);
    let cast = convert(Ty::Bytes);
    let named = vec![bytes.clone(), Set(0), Get(0), cast.clone()];
    assert_eq!(fold(named.clone(), 1), named);
    let check = call(Op::Check, vec![Ty::Bytes], Ty::Bytes);
    for code in [
        vec![
            bytes.clone(),
            call(
                Op::ExplicitHost("bytes_to_string".into()),
                vec![Ty::Bytes],
                Ty::String,
            ),
        ],
        vec![
            bytes.clone(),
            call(Op::Host("other".into()), vec![Ty::Bytes], Ty::String),
        ],
        vec![bytes.clone(), check.clone(), cast.clone()],
        vec![bytes.clone(), check, Set(0), Get(0), cast.clone()],
        vec![Get(0), cast.clone()],
        vec![
            bytes.clone(),
            Set(0),
            Get(0),
            cast.clone(),
            Step::Block(vec![Get(0)]),
        ],
        vec![
            bytes.clone(),
            Set(0),
            bytes.clone(),
            Set(0),
            Get(0),
            cast.clone(),
        ],
        vec![bytes, Set(0), Get(0), convert(Ty::BytesN(2))],
        vec![data(Ty::BytesN(3)), convert(Ty::BytesN(3))],
        vec![data(Ty::BytesN(2)), cast.clone()],
        vec![call(Op::Representation, vec![], Ty::Bytes), cast.clone()],
        vec![
            call(Op::Representation, vec![Ty::U32], Ty::Bytes),
            cast.clone(),
        ],
        vec![
            call(Op::Representation, vec![Ty::Bytes], Ty::String),
            cast.clone(),
        ],
        vec![Set(0), Get(0), cast.clone()],
        vec![cast],
    ] {
        assert_eq!(fold(code.clone(), 0), code);
    }
}
