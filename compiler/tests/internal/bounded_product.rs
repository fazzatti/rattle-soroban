use super::*;

fn program(source: &str) -> Program {
    let mut p = crate::soroban::build(source).unwrap();
    frontend::constants::simplify(&mut p);
    linear::forward_rows(&mut p);
    p
}

fn plans(p: &Program) -> Vec<linear::Space> {
    let mut spaces = linear::Space::plans(p);
    linear::Space::prepare_writebacks(p, &mut spaces);
    linear::Space::plan_records(p, &mut spaces);
    linear::Space::plan_packed(p, &mut spaces);
    linear::Space::plan_prepend(p, &mut spaces);
    linear::Space::plan_scales(p, &mut spaces);
    spaces
}

const VAULT: &str = include_str!("../../../examples/vault/vault.rt");

fn wide(n: &str) -> Step {
    Step::Call(Call {
        op: Op::Literal(n.into()),
        args: vec![],
        ret: Ty::I256,
    })
}

fn index(p: &Program, name: &str) -> usize {
    p.methods.iter().position(|m| m.name == name).unwrap()
}

#[test]
fn all_vault_products_are_bounded_including_the_positive_endpoint() {
    let mut p = program(VAULT);
    let mut spaces = plans(&p);
    let selected = p
        .methods
        .iter()
        .filter(|m| {
            matches!(
                m.name.as_str(),
                "ratio"
                    | "max_mint"
                    | "max_deposit"
                    | "priced_assets"
                    | "priced_supply"
                    | "convert_to_assets"
            )
        })
        .map(|m| (&m.name, &m.code))
        .collect::<Vec<_>>();
    assert!(eligible(&p, &spaces), "{selected:?}");
    for name in ["ratio", "max_mint", "max_deposit"] {
        assert!(p.methods[index(&p, name)]
            .code
            .iter()
            .any(|s| matches!(s,Step::Call(c) if product(c))));
    }
    assert!(!eligible(&p, &spaces[1..]));
    spaces[0].observes_handles = true;
    assert!(!eligible(&p, &spaces));
    spaces[0].observes_handles = false;
    // The same formal would become untrusted at a public boundary.
    p.defs.functions.get_mut("ratio").unwrap().public = true;
    assert!(!eligible(&p, &spaces));
    p.defs.functions.get_mut("ratio").unwrap().public = false;
    let source = index(&p, "priced_assets");
    let old = p.methods[source].code.clone();
    p.methods[source].code = vec![wide("2")];
    assert!(!eligible(&p, &spaces));
    p.methods[source].code = vec![Step::Invoke("priced_supply".into())];
    assert!(!eligible(&p, &spaces));
    p.methods[source].code = old.clone();
    p.methods[source]
        .code
        .splice(0..0, [wide("2"), Step::Return]);
    assert!(!eligible(&p, &spaces));
    p.methods[source].code = old;
    let deposit = index(&p, "max_deposit");
    let one = p.methods[deposit]
        .code
        .iter_mut()
        .find(|s| **s == wide("1"))
        .unwrap();
    *one = wide("2");
    // i128::MAX + 2 is outside the symmetric bound.
    assert!(!eligible(&p, &spaces));
}

const SIMPLE: &str = r"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,I256};
#[contract] pub struct C;
#[contractimpl] impl C {
    pub fn run(e: Env, x: i128, y: i128) -> Option<i128> {
        let a = I256::from_i128(&e, x);
        let b = I256::from_i128(&e, y);
        a.mul(&b).to_i128()
    }
}";

#[test]
fn a_second_method_cannot_hide_an_unbounded_product_inside_a_block() {
    let mut p = program(&SIMPLE.replace("impl C {", "impl C { pub fn echo(x:i128)->i128 { x }"));
    let spaces = plans(&p);
    let echo = index(&p, "echo");
    let plain = p.methods[echo].code.clone();
    let mul = p.methods[index(&p, "run")]
        .code
        .iter()
        .find(|s| matches!(s, Step::Call(c) if product(c)))
        .unwrap()
        .clone();
    // The real product in run already qualifies. Only the recursive
    // relevance check can bring this otherwise unrelated method into scope.
    for wrap in [Step::Block, Step::Old] {
        p.methods[echo].code = vec![wrap(plain.clone())];
        assert!(eligible(&p, &spaces));
        let mut hidden = vec![
            wide("170141183460469231731687303715884105729"),
            wide("1"),
            mul.clone(),
            Step::Drop,
        ];
        hidden.extend(plain.clone());
        p.methods[echo].code = vec![wrap(hidden)];
        assert!(!eligible(&p, &spaces));
    }
}

#[test]
fn no_unchecked_product_can_share_the_specialized_helper() {
    let mut p = program(SIMPLE);
    let mut spaces = plans(&p);
    assert!(eligible(&p, &spaces));
    spaces[0].bounded_product = true;
    assert!(!eligible(&p, &spaces));
    spaces[0].bounded_product = false;
    let original = p.methods[0].code.clone();
    let at = original
        .iter()
        .position(|s| matches!(s,Step::Call(c) if product(c)))
        .unwrap();
    let mul = original[at].clone();
    let huge = wide("170141183460469231731687303715884105729");
    let unsafe_pair = vec![huge.clone(), wide("1"), mul];
    let slot = p.methods[0].locals.len() as u32;
    p.methods[0].locals.push(Ty::I256);
    for mutation in [
        Step::While(vec![], unsafe_pair.clone()),
        Step::Bounded(unsafe_pair.clone(), vec![], 1),
        Step::Block(unsafe_pair.clone()),
        Step::If(unsafe_pair.clone(), vec![]),
        Step::Invoke("run".into()),
        Step::Invoke("missing".into()),
    ] {
        let mut code = original.clone();
        code.extend([Expr::literal(Ty::Bool, 1).code.remove(0), mutation]);
        p.methods[0].code = code;
        assert!(!eligible(&p, &spaces));
    }
    // A copy preserves the original fact. Neither a reassignment nor
    // a joined slot can silently retain it.
    let mut copy = original.clone();
    copy.splice(at..at, [Step::Set(slot), Step::Get(slot)]);
    p.methods[0].code = copy.clone();
    p.methods[0].code.insert(
        at + 2,
        Step::Call(Call {
            op: Op::Check,
            args: vec![Ty::I256],
            ret: Ty::I256,
        }),
    );
    assert!(eligible(&p, &spaces));
    for write in [
        vec![huge.clone(), Step::Set(slot)],
        vec![
            Expr::literal(Ty::Bool, 1).code.remove(0),
            Step::If(vec![huge.clone(), Step::Set(slot)], vec![]),
        ],
    ] {
        let mut mixed = copy.clone();
        mixed.splice(at + 1..at + 1, write);
        p.methods[0].code = mixed;
        assert!(!eligible(&p, &spaces));
    }
    p.methods[0].code = copy;
    p.methods[0].locals[slot as usize] = Ty::Val;
    assert!(!eligible(&p, &spaces));
    p.methods[0].code = original;
    p.methods[0].locals[0] = Ty::Bool;
    assert!(!eligible(&p, &spaces));
    p.methods[0].code.clear();
    assert!(!eligible(&p, &spaces));
    p.defs.functions.remove("run");
    assert!(!eligible(&p, &spaces));
}

#[test]
fn every_private_wide_input_needs_a_real_caller_with_a_fresh_bound() {
    let mut p = program(VAULT);
    let spaces = plans(&p);
    let caller = index(&p, "convert_to_assets");
    let sig = &p.defs.functions["ratio"];
    let ratio = index(&p, "ratio");
    let original = p.methods[caller].code.clone();
    let args = sig
        .args
        .iter()
        .map(|(_, ty)| {
            if *ty == Ty::I256 {
                wide("2")
            } else {
                Expr::literal(ty.clone(), 0).code.remove(0)
            }
        })
        .chain([Step::Invoke("ratio".into())])
        .collect::<Vec<_>>();
    p.methods[caller].code = args;
    assert!(!eligible(&p, &spaces));
    p.methods[caller].code = original;
    let n = sig.args.len();
    let mut forward = (0..n).map(|i| Step::Get(i as u32)).collect::<Vec<_>>();
    forward.push(Step::Invoke("ratio".into()));
    p.methods[ratio].code.extend(forward);
    assert!(!eligible(&p, &spaces));
}
