//! Check ownership-sensitive updates in the final guest, with no host
//! responses. Free words include noncanonical discriminants and payloads.
use super::*;

fn pack(x: &BV) -> BV {
    x.concat(u32v(4))
}

fn invalid(x: &BV) -> Bool {
    Bool::and(&[x.ne(word(2)), x.extract(31, 0).ne(u32v(4))])
}

const RESERVE: &str = r#"
    let mut current = x;
    let removed = current.take_if(|amount| {
        *amount = amount.wrapping_add(1);
        *amount <= limit
    });
"#;

fn take_result(bytes: &[u8], returned: bool) -> Bool {
    let x = BV::new_const("option", 64);
    let limit = BV::new_const("limit", 64);
    let next = x.extract(63, 32).bvadd(u32v(1));
    let condition = next.bvule(limit.extract(63, 32));
    let present = Bool::and(&[
        x.ne(word(2)),
        if returned { condition } else { condition.not() },
    ]);
    let trap = Bool::or(&[invalid(&x), limit.extract(31, 0).ne(u32v(4))]);
    inequivalence(
        Module::parse(bytes).run("run", &[x, limit]),
        Outcome {
            trap,
            word: present.ite(&pack(&next), &word(2)),
        },
    )
}

#[test]
fn take_if_observes_the_edited_value_and_retains_it_when_declined() {
    for (name, returned) in [("removed", true), ("current", false)] {
        let bytes = compile(
            "x:Option<u32>,limit:u32",
            "Option<u32>",
            &format!("{RESERVE} {name}"),
        );
        unsat(
            &format!("take_if {name} after mutable predicate"),
            take_result(&bytes, returned),
        );
    }
}

#[test]
fn a_strict_threshold_instead_of_an_inclusive_one_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = compile(
        "x:Option<u32>,limit:u32",
        "Option<u32>",
        &format!("{RESERVE} removed"),
    );
    let mut offsets = vec![];
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64LeU, offset) = op.unwrap() {
                    offsets.push(offset);
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    assert_eq!(bytes[offsets[0]], 0x58);
    bytes[offsets[0]] = 0x54; // i64.lt_u
    assert_eq!(
        solver_for(take_result(&bytes, true)).check(),
        SatResult::Sat
    );
}

#[test]
fn defaults_evaluate_on_exactly_the_specified_paths() {
    let x = BV::new_const("option", 64);
    let n = BV::new_const("default", 64);
    let empty = x.eq(word(2));
    let data = n.extract(63, 32);
    let default = data.bvadd(u32v(1));
    let selected = empty.ite(&default, &x.extract(63, 32));
    for (method, lazy) in [
        ("get_or_insert(n+1)", false),
        ("get_or_insert_with(|| n+1)", true),
    ] {
        let source =
            format!("let mut current=x; let v=current.{method}; *v=v.wrapping_add(5); current");
        let trap = Bool::or(&[
            invalid(&x),
            n.extract(31, 0).ne(u32v(4)),
            Bool::and(&[
                data.eq(u32v(u32::MAX)),
                if lazy {
                    empty.clone()
                } else {
                    Bool::from_bool(true)
                },
            ]),
        ]);
        prove(
            method,
            &compile("x:Option<u32>,n:u32", "Option<u32>", &source),
            &[x.clone(), n.clone()],
            Outcome {
                trap,
                word: pack(&selected.bvadd(u32v(5))),
            },
        );
    }
}

#[test]
fn every_mutable_option_path_has_the_same_wrapping_update() {
    let x = BV::new_const("optional", 64);
    for update in [
        "if let Some(n)=y.as_mut() { *n=n.wrapping_add(2); }",
        "if let Some(ref mut n)=y { *n=n.wrapping_add(2); }",
        "let Some(n)=y.as_mut() else {return None;}; *n=n.wrapping_add(2);",
        "y.as_mut().map(|n|{*n=n.wrapping_add(2); *n});",
        "y.iter_mut().for_each(|n| *n=n.wrapping_add(2));",
        "for n in &mut y { *n=n.wrapping_add(2); }",
        "if y.is_some() { *core::pin::Pin::new(&mut y).as_pin_mut().unwrap()=y.unwrap().wrapping_add(2); }",
        "if let Some(v)=y.take() { y.replace(v.wrapping_add(2)); }",
    ] {
        let body=format!("let mut y=x; {update} y");
        let next=pack(&x.extract(63,32).bvadd(u32v(2)));
        prove(update,&compile("x:Option<u32>","Option<u32>",&body),
            std::slice::from_ref(&x),Outcome{trap:invalid(&x),word:x.eq(word(2)).ite(&word(2),&next)});
    }
}

#[test]
fn swap_replace_take_and_reborrow_update_the_owners() {
    let a = BV::new_const("a", 64);
    let b = BV::new_const("b", 64);
    let trap = Bool::or(&[a.extract(31, 0).ne(u32v(4)), b.extract(31, 0).ne(u32v(4))]);
    let initial = r#"
        let mut x=a;
        let mut y=b;
        let alias=&mut x;
        let again=&mut *alias;
        core::mem::swap(again,&mut y);
        let before=core::mem::replace(alias, 9);
        let taken=core::mem::take(&mut y);
    "#;
    for (name, value) in [
        ("x", pack(&u32v(9))),
        ("y", pack(&u32v(0))),
        ("before", b.clone()),
        ("taken", a.clone()),
    ] {
        prove(
            &format!("borrowed swap {name}"),
            &compile("a:u32,b:u32", "u32", &format!("{initial} {name}")),
            &[a.clone(), b.clone()],
            Outcome {
                trap: trap.clone(),
                word: value,
            },
        );
    }
}

#[test]
fn tuple_scalar_replacement_writes_only_after_the_last_field_is_ready() {
    let [x, y] = ["x", "y"].map(|name| BV::new_const(name, 64));
    let valid = Bool::and(&[x.extract(31, 0).eq(u32v(4)), y.extract(31, 0).eq(u32v(4))]);
    let a = x.extract(63, 32);
    let b = y.extract(63, 32);
    let switch = a.bvult(&b);
    let first = switch.ite(&b, &a);
    let second = switch.ite(&a, &b);
    let prefix = r#"
        let mut p=(x,y);
        if p.0<p.1 {core::mem::swap(&mut p.0,&mut p.1);}
        p=(p.1.wrapping_add(1),p.0.wrapping_sub(1));
    "#;
    for (field, answer) in [("0", second.bvadd(u32v(1))), ("1", first.bvsub(u32v(1)))] {
        let wasm = compile("x:u32,y:u32", "u32", &format!("{prefix} p.{field}"));
        // Parsing with no allowed imports also checks that the tuple is
        // entirely local and the swap requires no host allocation.
        prove(
            &format!("tuple scalar replacement field {field}"),
            &wasm,
            &[x.clone(), y.clone()],
            Outcome {
                word: pack(&answer),
                trap: valid.not(),
            },
        );
    }
}

// Slice just this entry and its two private helpers from the Rattle
// guest. All three input words, including the ABI tags, remain free.
#[test]
fn a_two_owner_shift_is_atomic_even_on_a_helper_residual() {
    use wasm::Reply;
    let source = include_str!("../parity/directory/contract.rt")
        .split_once("pub fn compare(")
        .unwrap()
        .0;
    let bytes = artifact(&format!("{source}}}"));
    let module = Module::with_imports(&bytes, &[("v", "g", 2)]);
    let args = ["left", "right", "units"].map(|n| BV::new_const(n, 64));
    let valid = Bool::and(
        &args
            .iter()
            .map(|x| x.extract(31, 0).eq(u32v(4)))
            .collect::<Vec<_>>(),
    );
    let [a, b, n] = args.each_ref().map(|x| x.extract(63, 32).zero_ext(1));
    let sum = b.bvadd(&n);
    let diff = a.bvsub(&n);
    let accepted = Bool::and(&[n.bvule(&a), sum.extract(32, 32).eq(BV::from_u64(0, 1))]);
    let next = |v: &BV, old: &BV| accepted.ite(&pack(&v.extract(31, 0)), old);
    let handle = BV::new_const("tuple", 32).concat(u32v(75));
    let fail = Bool::new_const("allocation_failed");
    let (actual, events) = module.scripted(
        "shift",
        &args,
        &[Reply {
            import: 0,
            word: handle.clone(),
            trap: fail.clone(),
        }],
    );
    let event = &events[0];
    let trap = Bool::or(&[valid.not(), fail]);
    let changed = Bool::or(&[
        event.word_at(0).ne(next(&diff, &args[0])),
        event.word_at(8).ne(next(&sum, &args[1])),
        event.word_at(16).ne(flag(accepted, 64)),
    ]);
    unsat(
        "two mutable arguments and nested residual",
        Bool::or(&[
            inequivalence(actual, Outcome { trap, word: handle }),
            ledger::mismatch(event, &valid, &[pack(&u32v(0)), pack(&u32v(3))]),
            Bool::and(&[valid, changed]),
        ]),
    );
}

#[test]
fn a_stored_move_closure_keeps_one_private_state_across_calls() {
    let a = BV::new_const("initial", 64);
    let n = BV::new_const("step", 64);
    let initial = a.extract(63, 32);
    let step = n.extract(63, 32);
    let expected = initial.bvadd(step.bvadd(&step));
    let trap = Bool::or(&[a.extract(31, 0).ne(u32v(4)), n.extract(31, 0).ne(u32v(4))]);
    for (ret, value) in [("saved", initial), ("twice", expected)] {
        let body = format!(
            r#"let mut saved=a;
            let mut f=move|x:u32|{{saved=saved.wrapping_add(x);saved}};
            f(n);
            let twice=Some(n).map(&mut f).unwrap();
            {ret}"#
        );
        prove(
            &format!("closure {ret}"),
            &compile("a:u32,n:u32", "u32", &body),
            &[a.clone(), n.clone()],
            Outcome {
                trap: trap.clone(),
                word: pack(&value),
            },
        );
    }
}
