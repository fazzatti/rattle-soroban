//! Test the independent inductive argument even when recognition is
//! bypassed. Both the source and decoded programs must reject bad steps.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contracttype] enum Key { Known(u32), Total }
#[contracterror] #[repr(u32)] pub enum Error { Empty=2 }
#[contract]
pub fn enroll(e:Env, values:Vec<u32>) -> Result<(),Error>
    reads {}
    modifies { persistent[Key::Total] }
    ensures { persistent[Key::Total].unwrap() <= values.len() }
    reads { for i in 0..values.len() { persistent[Key::Known(values.get_unchecked(i))] } }
    modifies { for i in 0..values.len() { persistent[Key::Known(values.get_unchecked(i))] } }
{
    if values.is_empty() { return Err(Error::Empty); }
    let mut n = 0u32;
    for value in values.iter() {
        let k = Key::Known(value);
        if !e.storage().persistent().has(&k) {
            e.storage().persistent().set(&k,&());
            n += 1;
        }
    }
    e.storage().persistent().set(&Key::Total, &n);
    Ok(())
}"#;

fn inspect(src: &str, check: impl Fn(&mut Program)) {
    let wasm = crate::compile_unverified(src).unwrap().wasm;
    for replay in [false, true] {
        let mut p = crate::soroban::build(src).unwrap();
        if replay {
            backend::decode(&mut p, &wasm).unwrap();
        }
        check(&mut p)
    }
}

fn analyze(p: &Program) -> Res<[Unit<'_>; 2]> {
    let m = &p.methods[0];
    units(p, m, m.iteration.as_ref().unwrap())
}

#[test]
fn count_and_marker_are_preserved_in_both_passes() {
    inspect(SOURCE, |p| {
        let pair = analyze(p).unwrap();
        assert_eq!(pair[0].induction.len(), 6);
        assert_eq!(pair[1].item, Some("i"));
    });
    for (a, b) in [
        ("n += 1;", "n += 2;"),
        ("if !e.storage()", "if e.storage()"),
        ("&Key::Total, &n", "&Key::Total, &0u32"),
    ] {
        inspect(&SOURCE.replace(a, b), |p| assert!(analyze(p).is_err()));
    }
}

#[test]
fn entry_and_item_claims_cannot_read_a_table_from_the_wrong_phase() {
    // Each projection omits part of the execution. A stale marker could
    // look absent on exit, or a stale count could leak into the item proof.
    let claim = "ensures { persistent[Key::Total].unwrap() <= values.len() }";
    let original = crate::compile_unverified(SOURCE).unwrap().wasm;
    for wrong in [
        "ensures { if values.is_empty() { true } else {
            persistent[Key::Known(values.get_unchecked(0))].is_none()
        } }",
        "ensures { for i in 0..values.len() { persistent[Key::Total].is_none() } }",
    ] {
        let source = SOURCE.replace(claim, wrong);
        assert_eq!(crate::compile_unverified(&source).unwrap().wasm, original);
        inspect(&source, |p| {
            let err = analyze(p)
                .err()
                .expect("accepted a cross-phase observation");
            assert!(err.contains("membership rules may observe only"), "{err}");
        });
    }
}

#[test]
fn malformed_bindings_and_aliased_storage_invalidate_a_fold() {
    for change in [
        (|p: &mut Program| p.methods[0].iteration.as_mut().unwrap().collection = 1)
            as fn(&mut Program),
        |p| p.methods[0].locals[1] = Ty::U64,
        |p| {
            p.defs
                .storage
                .values_mut()
                .for_each(|s| s.layout = KeyLayout::Direct)
        },
        |p| {
            let m = &mut p.methods[0];
            let n = m.code.len();
            m.code[n - 4] = Step::Drop;
        },
        |p| {
            for s in &mut p.methods[0].code {
                if let Step::While(_, body) = s {
                    body[9] = Step::Drop;
                }
            }
        },
        |p| {
            for s in &mut p.methods[0].code {
                if let Step::While(test, _) = s {
                    test[0] = Step::Get(1);
                }
            }
        },
    ] {
        let mut p = crate::soroban::build(SOURCE).unwrap();
        change(&mut p);
        assert!(analyze(&p).is_err());
    }
}

#[test]
fn an_inverted_set_or_changed_increment_fails_the_actual_transition_check() {
    for (from, to, label) in [
        ("n += 1;", "n += 2;", "count"),
        ("if !e.storage()", "if e.storage()", "membership"),
    ] {
        inspect(&SOURCE.replace(from, to), |p| {
            let m = &p.methods[0];
            let at = m
                .code
                .iter()
                .position(|s| matches!(s, Step::While(..)))
                .unwrap();
            let pass = Pass::parse(&m.code[at - 7..=at + 1], 0, 2, &Ty::U32).unwrap();
            let marker = p
                .defs
                .storage
                .iter()
                .find(|(_, s)| s.value == Ty::Void)
                .unwrap()
                .0;
            let insertion = Insertion {
                pass,
                marker,
                element: &Ty::U32,
                collection: 0,
                total: 1,
            };
            let err = insertion.induction(p, m, &m.code[at - 9..at]).unwrap_err();
            assert!(err.contains(label), "{err}");
        });
    }
}
