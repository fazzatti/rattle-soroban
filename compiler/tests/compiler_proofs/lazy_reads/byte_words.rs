//! SDK Vec conversion is shallow. Validate exactly the selected array
//! on a live read, preserving the distinction between a missing word,
//! malformed payload and host failure.
use super::*;

const BYTE_VECTOR: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,FromVal,IntoVal,Val,Vec};
#[contract] pub struct Words;
#[contractimpl] impl Words {
    pub fn first(e:Env, raw:Vec<Val>, i:u32)->Val reads {} {
        let words=Vec::<[u8;4]>::from_val(&e,&&raw);
        words.get(i).into_val(&e)
    }
    pub fn status(e:Env, raw:Vec<Val>, i:u32)->u32 reads {} {
        let words=Vec::<[u8;4]>::from_val(&e,&&raw);
        match words.try_get(i) {
            Ok(Some(_)) => 1,
            Ok(None) => 0,
            Err(err) => err.get_code()
        }
    }
}"#;

fn expectation(source: &[u8], fallible: bool) -> Bool {
    let module = Module::with_imports(source, &[("v", "3", 1), ("v", "1", 2), ("b", "8", 1)]);
    let [input, position, element] =
        ["vector", "index", "payload"].map(|name| BV::new_const(name, 64));
    let count = BV::new_const("count", 32);
    let width = BV::new_const("byte_count", 32);
    let valid = Bool::and(&[
        input.extract(31, 0).eq(u32v(75)),
        position.extract(31, 0).eq(u32v(4)),
    ]);
    let mut trace = Trace::default();
    let len = trace.call(&valid, 0, vec![input.clone()], count.concat(u32v(4)));
    let inside = position.extract(63, 32).bvult(&count);
    let read = Bool::and(&[len.clone(), inside.clone()]);
    let missing = Bool::and(&[len, inside.not()]);
    let args = [input, position];
    let got = trace.call(&read, 1, args.to_vec(), element.clone());
    let bytes = element.extract(31, 0).eq(u32v(72));
    let size = width.concat(u32v(4));
    let checked = trace.call(
        &Bool::and(&[got.clone(), bytes.clone()]),
        2,
        vec![element.clone()],
        size,
    );
    let correct = width.eq(u32v(4));
    let good = Bool::and(&[checked.clone(), correct.clone()]);
    if fallible {
        // The success arm reuses exactly this checked word. Neither
        // a valid payload nor a malformed one repeats the host call.
        let wrong_type = Bool::and(&[got, bytes.not()]);
        let wrong_size = Bool::and(&[checked, correct.not()]);
        let success = Bool::or(&[
            missing.clone(),
            good,
            wrong_type.clone(),
            wrong_size.clone(),
        ]);
        let status = missing.ite(
            &u32v(0),
            &wrong_type.ite(&u32v(8), &wrong_size.ite(&u32v(9), &u32v(1))),
        );
        trace.compare(
            &module,
            "status",
            &args,
            Outcome {
                word: status.concat(u32v(4)),
                trap: success.not(),
            },
        )
    } else {
        let outcome = Outcome {
            word: inside.ite(&element, &word(2)),
            trap: Bool::or(&[missing, good]).not(),
        };
        trace.compare(&module, "first", &args, outcome)
    }
}

#[test]
fn local_byte_arrays_validate_only_the_selected_value() {
    let bytes = artifact(BYTE_VECTOR);
    unsat(
        "byte vector read checks exact width or traps",
        expectation(&bytes, false),
    );
    unsat(
        "byte vector lookup reports both conversion errors",
        expectation(&bytes, true),
    );
    let changed = artifact(&BYTE_VECTOR.replace("[u8;4]", "[u8;5]"));
    for test in [false, true] {
        let solver = solver_for(expectation(&changed, test));
        assert_eq!(solver.check(), SatResult::Sat);
    }
}
