use super::*;
use std::collections::{BTreeMap as Map, BTreeSet as Set};
use wasmi::{Engine, Linker, Module, Store, TypedFunc};

fn program(body: &str) -> Program {
    let mut p = crate::soroban::build(&format!(
        r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use alloc::collections::{{BTreeMap, BTreeSet}};
use soroban_sdk::{{contract, contractimpl}};
#[contract]
pub struct Board;
#[contractimpl]
impl Board {{
    pub fn run(a:u32,b:u32,c:u32)->u32 reads {{}} {{ {body} }}
}}"#
    ))
    .unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

type Run = TypedFunc<(i64, i64, i64), i64>;

fn runner(mut p: Program) -> (Store<()>, Run) {
    let original = p.methods[0].code.clone();
    assert!(Space::plans(&p)[0].enabled, "{original:?}");
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 0);
    lift::decode(&mut p, &wasm).unwrap();
    assert_eq!(p.methods[0].code, original);
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance.get_typed_func(&store, "run").unwrap();
    (store, run)
}

fn word(n: u32) -> i64 {
    (i64::from(n) << 32) | 4
}

fn cases(mut visit: impl FnMut(u32, u32, u32)) {
    let keys = [0, 1, 2, i32::MAX as u32, i32::MIN as u32, u32::MAX];
    for a in keys {
        for b in keys {
            for c in keys {
                visit(a, b, c);
            }
        }
    }
}

#[test]
fn signed_order_replacement_and_iteration_match_rust_including_equal_extrema() {
    let (mut store, f) = runner(program(
        "
        let mut items = BTreeMap::from([(a as i32,1u32),(b as i32,2u32)]);
        items.insert(c as i32, 4u32);
        let mut trace = items.len() as u32;
        #[bounded(3)]
        for (&key, &value) in &items {
            trace = trace.wrapping_mul(31).wrapping_add((key as u32) ^ value);
        }
        trace
    ",
    ));
    cases(|a, b, c| {
        let mut items = Map::from([(a as i32, 1u32), (b as i32, 2u32)]);
        items.insert(c as i32, 4);
        let mut trace = items.len() as u32;
        for (key, value) in items {
            trace = trace.wrapping_mul(31).wrapping_add((key as u32) ^ value);
        }
        assert_eq!(
            f.call(&mut store, (word(a), word(b), word(c))).unwrap(),
            word(trace)
        );
    });
}

#[test]
fn unsigned_set_removal_retains_sibling_values_and_checked_first_last() {
    let (mut store, f) = runner(program(
        "
        let mut ids = BTreeSet::from([a,b,1u32]);
        let frozen = ids.clone();
        let changed = ids.remove(&c);
        ids.insert(c);
        *ids.first().unwrap() ^ *ids.last().unwrap() ^ (*frozen.first().unwrap()).rotate_left(9)
            ^ ((changed as u32) << 2) ^ (ids.len() as u32)
    ",
    ));
    cases(|a, b, c| {
        let mut ids = Set::from([a, b, 1u32]);
        let frozen = ids.clone();
        let changed = ids.remove(&c);
        ids.insert(c);
        let want = *ids.first().unwrap()
            ^ *ids.last().unwrap()
            ^ frozen.first().unwrap().rotate_left(9)
            ^ ((changed as u32) << 2)
            ^ (ids.len() as u32);
        assert_eq!(
            f.call(&mut store, (word(a), word(b), word(c))).unwrap(),
            word(want)
        );
    });
}

#[test]
fn missing_index_traps_and_a_new_invocation_starts_empty() {
    let (mut store, f) = runner(program(
        "
        let mut items = BTreeMap::<u32,u32>::new();
        items.insert(a,b);
        items[&c]
    ",
    ));
    cases(|a, b, c| {
        let got = f.call(&mut store, (word(a), word(b), word(c)));
        if a == c {
            assert_eq!(got.unwrap(), word(b));
        } else {
            assert!(got.is_err());
        }
    });
}

#[test]
fn edited_pairs_and_conversions_have_to_use_the_exact_tree_type() {
    let t = Ty::HeapMap(Box::new(Ty::U32), Box::new(Ty::Bool));
    let map = t.tree_repr();
    let init = Call {
        op: Op::Host("map_new".into()),
        args: vec![],
        ret: map.clone(),
    };
    let view_call = Call {
        op: Op::Representation,
        args: vec![map.clone()],
        ret: t.clone(),
    };
    assert!(closed(&init, &[Step::Call(view_call.clone())]));
    assert!(!closed(&init, &[]));
    assert!(!closed(&init, &[Step::Return]));
    assert!(!closed(&init, &[Step::Get(0), Step::Drop]));
    assert!(!view(&init));
    let escape = Call {
        op: Op::Convert,
        args: vec![t],
        ret: Ty::Val,
    };
    assert!(!closed(&escape, &[]));
    assert_eq!(size("map_new", &init, &[]), Some(0));
    assert_eq!(size("map_new", &escape, &[]), None);
    let put = Call {
        op: Op::Host("map_put".into()),
        args: vec![map.clone(), Ty::U32, Ty::Bool],
        ret: map.clone(),
    };
    // Literal entries can follow map_new directly, before the tree view.
    let key = Step::Call(Call {
        op: Op::Literal("7".into()),
        args: vec![],
        ret: Ty::U32,
    });
    let value = Step::Call(Call {
        op: Op::Literal("true".into()),
        args: vec![],
        ret: Ty::Bool,
    });
    let mut entry = [key, value, Step::Call(put.clone())];
    assert!(closed(&init, &entry));
    entry[2] = Step::Call(init.clone());
    assert!(!closed(&init, &entry));
    entry[2] = Step::Call(put.clone());
    entry[0] = Step::Call(Call {
        op: Op::Host("get_ledger_sequence".into()),
        args: vec![],
        ret: Ty::U32,
    });
    assert!(!closed(&init, &entry));
    assert_eq!(size("map_put", &put, &[30, 0, 0]), Some(32));
    for old in [32, usize::MAX - 1, usize::MAX] {
        assert_eq!(size("map_put", &put, &[old, 0, 0]), None);
    }
    let mut wrong = init.clone();
    wrong.ret = Ty::Map(Box::new(Ty::U64), Box::new(Ty::Bool));
    assert_eq!(size("map_new", &wrong, &[]), None);
    for (key, ret) in [(Ty::I32, Ty::Bool), (Ty::U32, Ty::U32)] {
        let c = Call {
            op: Op::Host("map_get".into()),
            args: vec![map.clone(), key],
            ret,
        };
        assert_eq!(size("map_get", &c, &[2, 0]), None);
    }
}

#[test]
fn a_large_run_or_a_composite_key_keeps_the_host_fallback() {
    let mut body = "let mut items=BTreeMap::<u32,u32>::new();".to_string();
    for i in 0..17 {
        body.push_str(&format!("items.insert({i}u32,a);"));
    }
    body.push_str("items.len() as u32");
    let entries = program(&body);
    assert!(!Space::plans(&entries)[0].enabled);
    let composite = program("let items=BTreeMap::from([((a,b),c)]);items.len() as u32");
    assert!(!Space::plans(&composite)[0].enabled);
}
