//! SDK 30.1.0 converts Option<Val> and Result<Val, Error> by forwarding
//! the payload word. Only the host decides whether a return is an error.
use super::*;

fn shorthand(output: &str, body: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub fn run(v:Val) -> {output} reads {{}} {{ {body} }}"#
    ))
}

#[test]
fn the_sdk_forwards_all_words_and_only_the_shorthand_traps_on_ambiguous_tags() {
    let v = BV::new_const("word", 64);
    let args = std::slice::from_ref(&v);
    let void = v.eq(word(2));
    let error = v.extract(7, 0).eq(BV::from_u64(3, 8));
    for (ty, make, reserved) in [
        ("Option<Val>", "Some(v)", void),
        ("Result<Val,Error>", "Ok(v)", error),
    ] {
        let bytes = compile("v:Val", ty, make);
        prove(
            &format!("SDK {make} identity"),
            &bytes,
            args,
            total(v.clone()),
        );

        let static_bytes = shorthand(ty, make);
        prove(
            &format!("shorthand {make} reserved tag"),
            &static_bytes,
            args,
            Outcome {
                trap: reserved,
                word: v.clone(),
            },
        );
    }
}

#[test]
fn the_presence_contract_returns_the_unmodified_code_on_the_requested_path() {
    let binary = artifact(include_str!("../parity/presence/contract.rt"));
    // Other exports use collections and storage. Neither observation
    // below may dispatch even one of those imported functions.
    let module = Module::with_imports(
        &binary,
        &[
            ("m", "9", 3), // make_note constructs a record before the first export.
            ("v", "1", 2),
            ("x", "0", 2),
            ("v", "3", 1),
            ("v", "8", 1),
            ("v", "5", 1),
            ("v", "9", 1),
            ("v", "7", 1),
            ("m", "4", 2),
            ("m", "1", 2),
            ("l", "_", 3),
            ("l", "2", 2),
            ("l", "0", 2),
            ("l", "1", 2),
            ("m", "c", 4),
            ("b", "m", 3),
            ("v", "0", 3),
            ("v", "h", 3),
            ("v", "g", 2),
        ],
    );
    let v = BV::new_const("input", 64);
    let reject = BV::new_const("reject", 64);
    unsat(
        "presence.optional arbitrary word",
        inequivalence(
            module.run("optional", std::slice::from_ref(&v)),
            total(v.clone()),
        ),
    );
    // The checked u32 and the contract error share all 32 high bits.
    // Only the low half changes, from the U32 tag to the contract error.
    let result = reject
        .eq(word(1))
        .ite(&v.extract(63, 32).concat(u32v(3)), &v);
    let valid = Bool::and(&[v.extract(31, 0).eq(u32v(4)), reject.bvule(word(1))]);
    unsat(
        "presence.outcome exact Error word",
        inequivalence(
            module.run("outcome", &[v, reject]),
            Outcome {
                trap: valid.not(),
                word: result,
            },
        ),
    );
}

#[test]
fn reinstating_a_guard_changes_the_sdk_contract_even_with_a_valid_input() {
    let v = BV::new_const("witness", 64);
    let args = std::slice::from_ref(&v);
    let sdk = compile("v:Val", "Option<Val>", "Some(v)");
    let guarded = shorthand("Option<Val>", "Some(v)");
    let differs = inequivalence(
        Module::parse(&guarded).run("run", args),
        Module::parse(&sdk).run("run", args),
    );
    let solver = solver_for(differs);
    assert_eq!(solver.check(), SatResult::Sat);
    let witness = solver
        .get_model()
        .unwrap()
        .eval(&v, true)
        .unwrap()
        .as_u64()
        .unwrap();
    assert_eq!(witness, 2);

    let replay = |bytes: &[u8]| {
        let engine = wasmi::Engine::default();
        let module = wasmi::Module::new(&engine, bytes).unwrap();
        let mut store = wasmi::Store::new(&engine, ());
        let instance = wasmi::Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .unwrap();
        let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
        run.call(&mut store, witness as i64)
    };
    assert_eq!(replay(&sdk).unwrap(), 2);
    assert!(replay(&guarded).is_err());
}
