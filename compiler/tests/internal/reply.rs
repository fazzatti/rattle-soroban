//! Check the verifier's tag and reply classification independently of
//! frontend rejection, including a deliberately ill-typed reply.
use super::*;

#[test]
fn only_contract_errors_can_be_the_declared_channel_of_a_forwarded_reply() {
    let program = crate::soroban::build(
        r#"#![no_std]
        use soroban_sdk::*;
        #[contract] pub struct Test;
        #[contracttype] #[repr(u32)] pub enum Color { Red = 3 }
        #[contracterror] #[repr(u32)] pub enum Problem { Expired = 3 }
        #[contractimpl] impl Test { pub fn echo(c: Color) -> Color { c } }
        "#,
    )
    .unwrap();
    let mut x = Execution::new(&program, &program.methods[0], None, None);
    let reply = |name: &str| Ty::Result(Box::new(Ty::Val), Box::new(Ty::Named(name.into())));
    let problem = reply("Problem");
    let color = reply("Color");
    assert!(
        matches!(x.reply_error(&problem), Some((_, Accepted::Declared(codes))) if codes["Expired"] == 3)
    );
    assert!(x.reply_error(&color).is_none());
    let bad = Ty::Result(
        Box::new(Ty::Option(Box::new(Ty::Val))),
        Box::new(Ty::Named("Color".into())),
    );
    let raw = Value::atom(Ty::Val, Int::from(2));
    assert!(x.sparse_output(&raw, &bad, &boolean(true)).is_none());
    assert!(x.reply_error(&reply("Missing")).is_none());
    assert_eq!(x.aggregate_tag(&Ty::Named("Color".into())), Ty::U32.tag());
    assert_eq!(
        x.aggregate_tag(&Ty::Named("Problem".into())),
        Ty::Error.tag()
    );
    assert_eq!(x.aggregate_tag(&Ty::Named("Missing".into())), None);

    // The identical discriminant 3 is not enough to identify a contract
    // error. An absent optional error has only the Void tag, and a color
    // can never become an error even when the optional payload is present.
    let raw = Int::new_const("reply_tag_carrier");
    let solver = z3::Solver::new();
    for (name, expected) in [("Problem", raw.ne(0)), ("Color", boolean(false))] {
        let value = Value::atom(Ty::Option(Box::new(Ty::Named(name.into()))), raw.clone());
        assert_eq!(
            solver.check_assumptions(&[x.has_wire_tag(&value, &Ty::Error).ne(&expected)]),
            z3::SatResult::Unsat
        );
        assert_eq!(
            solver.check_assumptions(&[x.has_wire_tag(&value, &Ty::Void).ne(raw.eq(0))]),
            z3::SatResult::Unsat
        );
    }

    // In the reverse nesting direction a successful unit result carries
    // Void, while only the failure channel can carry Error.
    let unit = Value::atom(
        Ty::Result(Box::new(Ty::Void), Box::new(Ty::Named("Problem".into()))),
        raw.clone(),
    );
    for (tag, expected) in [(Ty::Void, raw.gt(0)), (Ty::Error, raw.le(0))] {
        assert_eq!(
            solver.check_assumptions(&[x.has_wire_tag(&unit, &tag).ne(&expected)]),
            z3::SatResult::Unsat
        );
    }
}

// Run the symbolic frame *before* the Soroban boundary rejects a returned
// Error. A successful-exit postcondition cannot witness the failure word.
#[test]
fn a_sparse_return_preserves_the_full_error_word_even_for_a_rejected_payload() {
    use z3::SatResult::{Sat, Unsat};
    const SOURCE: &str = r#"#![no_std]
        use soroban_sdk::*;
        use soroban_sdk::xdr::{ScErrorType, ScErrorCode};
        #[contract] pub struct Test;
        #[contracterror] #[derive(Clone, Copy, Debug)] #[repr(u32)]
        pub enum Refusal { Denied = 3 }
        #[contractimpl] impl Test {
            pub fn declared(raw: Val, fail: bool) -> Result<Option<Val>, Refusal> {
                let gate: Result<u32, Refusal> = if fail { Err(Refusal::Denied) } else { Ok(1) };
                let _ = gate?;
                Ok(Some(raw))
            }
            pub fn unrestricted(raw: Val, fail: bool) -> Result<Option<Val>, Error> {
                let gate: Result<u32, Error> = if fail {
                    Err(Error::from_type_and_code(ScErrorType::Value, ScErrorCode::MissingValue))
                } else { Ok(1) };
                let _ = gate?;
                Ok(Some(raw))
            }
        }
    "#;
    const CONTRACT: u64 = (3 << 32) | 3;
    const VALUE: u64 = CONTRACT | (8 << 8);
    const UNKNOWN: u64 = (91 << 32) | 3;
    let wasm = crate::compile_unverified(SOURCE).unwrap().wasm;
    for decoded in [false, true] {
        let mut p = crate::soroban::build(SOURCE).unwrap();
        if decoded {
            crate::soroban::backend::decode(&mut p, &wasm).unwrap();
        }
        for (name, residual) in [("declared", CONTRACT), ("unrestricted", VALUE)] {
            let m = p.methods.iter().find(|m| m.name == name).unwrap();
            let mut x = Execution::new(&p, m, None, None);
            let bits = x.input(&Ty::U64, Int::new_const("bits")).raw;
            let mut raw = x.input(&Ty::Val, Int::new_const("arg_raw"));
            raw.local_bits = Some(bits.clone());
            raw.term = Rc::new(Term::Wire(bits.clone()));
            let fail = Bool::new_const("fail");
            let (out, _) = x
                .invoke_frame(m, vec![raw, Value::boolean(fail.clone())], boolean(true))
                .unwrap();
            let expected = fail.ite(&Int::from(residual), &bits);
            let error = expected.modulo(256).eq(3);
            let actual = out.local_bits.as_ref().unwrap();
            let Ty::Result(_, err) = &out.ty else {
                panic!()
            };
            let number = function(&format!("unbox_{err:?}"), std::slice::from_ref(&out));
            let channel = if name == "declared" {
                let known = expected.eq(CONTRACT);
                let valid = x.recheck(&out).unwrap();
                all(&[valid.eq(error.implies(&known)), known.implies(number.eq(3))])
            } else {
                assert!(x.recheck(&out).is_none());
                error.implies(number.eq(&expected))
            };
            let check = |query: &Bool| solve::solver(&x.domain, query).unwrap().check();
            // Extracting the nested payload may refresh an object handle.
            // Every tag and every immediate (including all Error words)
            // must remain exact. Never assert identity of relative handles.
            let tag = expected.modulo(256);
            let object = all(&[tag.ge(64), tag.lt(80)]);
            let correct = all(&[
                all(&x.guards),
                actual.modulo(256).eq(&tag),
                object.not().implies(actual.eq(&expected)),
                out.present().eq(error.not()),
                channel,
            ]);
            assert_eq!(check(&correct.not()), Unsat, "{name}, decoded={decoded}");
            // Neither changing only the category nor replacing the payload
            // with the declared variant may pass on a rejected frame.
            let other = if residual == CONTRACT {
                VALUE
            } else {
                CONTRACT
            };
            assert_eq!(check(&all(&[fail.clone(), actual.ne(other)])), Sat);
            let bytes = (1u64 << 32) | soroban_env_common::Tag::BytesObject as u64;
            assert_eq!(
                check(&all(&[fail.not(), bits.eq(bytes), actual.ne(&bits)])),
                Sat
            );
            for sample in [CONTRACT, VALUE, UNKNOWN, 2] {
                assert_eq!(
                    check(&all(&[fail.not(), bits.eq(sample), actual.eq(sample)])),
                    Sat
                );
            }
        }
    }
}
