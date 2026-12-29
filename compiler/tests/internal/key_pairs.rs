use super::*;
use crate::OptimizationGoal;

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    forward_rows(&mut p);
    p
}

fn plans(p: &Program) -> Vec<Space> {
    let mut spaces = Space::plans(p);
    Space::prepare_writebacks(p, &mut spaces);
    Space::plan_records(p, &mut spaces);
    Space::plan_packed(p, &mut spaces);
    spaces
}

const CREDITS: &str = include_str!("../../../examples/credits/credits.rt");
const PUBLIC: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract, contractimpl, contracttype, Address, Env};
#[contracttype] enum Key { Pair((Address, u32)) }
#[contract] pub struct Registry;
#[contractimpl]
impl Registry {
    pub fn replace(env: Env, owner: Address, index: u32, value: u32) -> u32 {
        let key = Key::Pair((owner, index));
        let store = env.storage().persistent();
        let old: u32 = store.get(&key).unwrap_or(0);
        store.set(&key, &value);
        old
    }
}
"#;

#[test]
fn private_and_public_keys_share_only_the_tagged_vector_and_replay_the_fields() {
    for (source, name) in [(CREDITS, "spend"), (PUBLIC, "replace")] {
        for goal in [OptimizationGoal::Memory, OptimizationGoal::Cpu] {
            let mut p = program(source);
            p.defs.optimization = goal;
            let id = p.methods.iter().position(|m| m.name == name).unwrap();
            let spaces = plans(&p);
            let space = &spaces[id];
            let mut uses = Uses::default();
            uses.scan(&p.methods[id].code);
            let pair = uses
                .calls
                .iter()
                .copied()
                .find(|c| matches!(c.op, Op::Pack(_)) && matches!(c.ret, Ty::Tuple(_)))
                .unwrap();
            assert!(matches!(space.helper(pair), Helper::Typed(_)));
            let mut accesses = 0;
            for c in &space.prepared {
                match &c.op {
                    Op::Variant(_) => assert!(matches!(space.helper(c), Helper::Typed(_))),
                    Op::Storage(..) => {
                        accesses += 1;
                        assert!(matches!(space.helper(c), Helper::Keyed(_)));
                    }
                    _ => unreachable!(),
                }
            }
            assert_eq!(accesses, 2, "{name}");
            let fields = uses
                .calls
                .iter()
                .copied()
                .filter(|c| matches!(&c.op, Op::Field(k) if k == "1") && c.ret == pair.ret)
                .collect::<Vec<_>>();
            assert_eq!(fields.len(), 2);
            assert!(fields
                .iter()
                .all(|c| matches!(space.helper(c), Helper::Buffer(_))));
            let original = p.methods[id].code.clone();
            let (wasm, _) = encode(&p).unwrap();
            let module = wasmi::Module::new(&wasmi::Engine::default(), &wasm[..]).unwrap();
            for import in module.imports() {
                let entry = host::IMPORTS
                    .iter()
                    .find(|h| (h.1, h.2) == (import.module(), import.name()))
                    .unwrap();
                assert!(!matches!(
                    entry.0,
                    "vec_get" | "vec_unpack_to_linear_memory"
                ));
            }
            lift::decode(&mut p, &wasm).unwrap();
            assert_eq!(p.methods[id].code, original);
        }
    }
}

#[test]
fn the_original_pair_constructor_and_both_checked_words_are_required() {
    let p = program(PUBLIC);
    let m = p.methods.iter().find(|m| m.name == "replace").unwrap();
    let owner = Ty::Named("Key".into());
    let payload = Ty::Tuple(vec![Ty::Address, Ty::U32]);
    let accepted = |method: &Method, space: &Space| {
        let mut u = Uses::default();
        u.scan(&method.code);
        u.key_pair(&p.defs, method, space, &payload, &owner)
    };
    let mut space = Space::default();
    assert!(accepted(m, &space));
    space.enabled = true;
    assert!(!accepted(m, &space));
    space.enabled = false;
    space.observes_handles = true;
    assert!(!accepted(m, &space));
    space.observes_handles = false;
    space.offsets.push_back((0, 2));
    assert!(!accepted(m, &space));
    space.offsets.clear();
    let index = m
        .code
        .iter()
        .position(|s| {
            matches!(s, Step::Call(c)
        if c.ret == payload && matches!(c.op, Op::Pack(_)))
        })
        .unwrap();
    let Step::Call(pair) = &m.code[index] else {
        unreachable!()
    };
    space.packed.insert(pair.clone());
    assert!(!accepted(m, &space));
    space.packed.clear();
    let reject = |code: Code| {
        let mut method = m.clone();
        method.code = code;
        assert!(!accepted(&method, &space));
    };
    for step in [
        Step::Call(pair.clone()),
        Step::While(vec![], vec![]),
        Step::Call(Call {
            op: Op::Representation,
            args: vec![Ty::Val],
            ret: payload.clone(),
        }),
        Step::Call(Call {
            op: Op::Check,
            args: vec![Ty::Val],
            ret: Ty::Option(Box::new(payload.clone())),
        }),
    ] {
        let mut code = m.code.clone();
        code.push(step);
        reject(code);
    }
    let mut code = m.code.clone();
    code.remove(index);
    reject(code);
    for (at, step) in [
        (0, Step::Drop),
        (0, Step::Get(1)),
        (index - 2, Step::Get(1)),
        (index - 1, Step::Get(0)),
        (index - 1, Step::Set(0)),
        (
            index,
            Step::Call(Call {
                op: Op::Check,
                ..pair.clone()
            }),
        ),
    ] {
        let mut code = m.code.clone();
        code[at] = step;
        reject(code);
    }
    // A valid pack in a conditional block is not the straight-line
    // constructor checked by this plan.
    let mut code = m.code.clone();
    code[index] = Step::Block(vec![Step::Call(pair.clone())]);
    reject(code);
    let mut uses = Uses::default();
    uses.scan(&m.code);
    // A plain address payload is a single object, even if this method
    // also constructs a tuple containing the same checked address.
    assert!(!uses.key_pair(&p.defs, m, &space, &Ty::Address, &owner));
    let mut truncated = m.clone();
    truncated.code.truncate(index);
    assert!(!uses.key_pair(&p.defs, &truncated, &space, &payload, &owner));
}

#[test]
fn an_argument_tuple_keeps_its_checked_decoder() {
    let source = PUBLIC
        .replace("owner: Address, index: u32", "pair: (Address, u32)")
        .replace("Key::Pair((owner, index))", "Key::Pair(pair)");
    let mut p = program(&source);
    let id = p.methods.iter().position(|m| m.name == "replace").unwrap();
    let spaces = plans(&p);
    assert!(spaces[id].prepared.is_empty());
    let mut uses = Uses::default();
    uses.scan(&p.methods[id].code);
    assert!(uses
        .calls
        .iter()
        .any(|c| matches!(&c.op, Op::Field(k) if k == "1")
            && matches!(spaces[id].helper(c), Helper::Typed(_))));
    let original = p.methods[id].code.clone();
    let (wasm, _) = encode(&p).unwrap();
    lift::decode(&mut p, &wasm).unwrap();
    assert_eq!(p.methods[id].code, original);
}
