//! Compiler controls for the effect-free accumulator proof. The host
//! operations have only their types and observational equality here.
use super::*;

const UPDATE: &str = r#"
    let prior = state.to_bytes();
    let selected = if prior == part { prior } else { part };
    state = e.crypto().sha256(&selected.into());
"#;

fn source(body: &str, clauses: &str, prefix: &str) -> String {
    format!(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]
pub fn last(e: Env, seed: Bytes, xs: Vec<BytesN<32>>) -> BytesN<32>
    reads {{}}
    {clauses}
{{
    {prefix}
    let mut state = e.crypto().sha256(&seed);
    for part in xs.iter() {{ {body} }}
    state.to_bytes()
}}"#
    )
}

fn sample() -> Program {
    crate::soroban::build(&source(UPDATE, "", "")).unwrap()
}

fn verify(src: &str) -> Result<(), String> {
    let plain = crate::compile_unverified(src)?;
    let compiled = crate::compile(src, true)?;
    assert_eq!(compiled.wasm, plain.wasm);
    crate::verifier::verify(&compiled.wasm, &compiled.checks.unwrap().contracts, None)
        .map_err(|e| e.to_string())
}

#[test]
fn last_step_returns_the_seed_only_on_the_empty_path() {
    let rule = r#"ensures { if xs.len() == 0 {
        result == e.crypto().sha256(&seed).to_bytes()
    } else {
        result == e.crypto().sha256(&xs.get_unchecked(xs.len()-1).into()).to_bytes()
    } }"#;
    let src = source(UPDATE, rule, "");
    verify(&src).unwrap();
    for wrong in [
        src.replace("xs.len()-1", "0"),
        src.replace("== e.crypto().sha256(&seed)", "!= e.crypto().sha256(&seed)"),
    ] {
        let failure = verify(&wrong).unwrap_err();
        assert!(failure.contains("ensures"), "{failure}");
    }
}

fn distribution() -> String {
    let rules = include_str!("../parity/stellar/rules/merkle_distribution.rules");
    let (constructor, claim) = rules.split_once("\n\nfn claim\n").unwrap();
    let constructor = constructor.strip_prefix("fn __constructor\n").unwrap();
    let src = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::*;
#[contracttype]
enum DataKey { RootHash, TokenAddress, Claimed(u32) }
#[contracterror]
#[repr(u32)]
pub enum Error { AlreadyClaimed = 1, InvalidProof = 2 }
#[contract]
pub struct Claims;
#[contractimpl]
impl Claims {
    pub fn __constructor(env: Env, root_hash: BytesN<32>,token: Address, funding_amount: i128, funding_source: Address)
        // INIT
    {
        let store=env.storage().instance();
        store.set(&DataKey::RootHash,&root_hash);
        store.set(&DataKey::TokenAddress,&token);
        token::TokenClient::new(&env,&token).transfer(&funding_source,&env.current_contract_address(),&funding_amount);
    }
    pub fn claim(env:Env,index:u32,receiver:Address,amount:i128,proof:Vec<BytesN<32>>) -> Result<(),Error>
        // RULES
    {
        let store=env.storage().instance();
        let key=DataKey::Claimed(index);
        if store.has(&key) {return Err(Error::AlreadyClaimed);}
        let mut state=env.crypto().sha256(&Bytes::new(&env));
        for item in proof {
            let a=state.to_array();
            let b=item.to_array();
            let (x,y)=if a<b {(a,b)} else {(b,a)};
            let mut packed=[0u8;64];
            packed[..32].copy_from_slice(&x);
            packed[32..].copy_from_slice(&y);
            state=env.crypto().sha256(&Bytes::from_array(&env,&packed));
        }
        let root:BytesN<32>=store.get(&DataKey::RootHash).unwrap();
        if root!=state.to_bytes() {return Err(Error::InvalidProof);}
        let token:Address=store.get(&DataKey::TokenAddress).unwrap();
        token::TokenClient::new(&env,&token).transfer(&env.current_contract_address(),&receiver,&amount);
        store.set(&key,&());
        Ok(())
    }
}"#;
    src.replace("// INIT", constructor)
        .replace("// RULES", claim)
}

#[test]
fn frame_transfer_and_duplicate_rejection_are_checked_after_the_fold() {
    let src = distribution();
    verify(&src).unwrap();
    for (from, to, message) in [
        ("&receiver,&amount", "&receiver,&(amount-1)", "calls"),
        (
            "store.set(&key,&());",
            "if false {store.set(&key,&());}",
            "ensures",
        ),
        ("if store.has(&key)", "if false", "traps_if"),
        (
            "store.set(&key,&());",
            "store.set(&DataKey::Claimed(index+1),&());store.set(&key,&());",
            "modifies",
        ),
    ] {
        let err = verify(&src.replace(from, to)).unwrap_err();
        assert!(err.contains(message), "{from}: {err}");
    }
}

#[test]
fn only_a_real_short_execution_can_establish_reachability() {
    for src in [
        source(UPDATE, "", "assert!(xs.len() > 1);"),
        source(&format!("assert!(false);{UPDATE}"), "", ""),
    ] {
        let err = crate::compile(&src, true).err().unwrap();
        assert!(err.contains("fold witness"), "{err}");
    }
    verify(&source(UPDATE, "", "assert!(xs.len() == 1);")).unwrap();
}

#[test]
fn may_fail_sdk_replies_are_not_a_totality_assumption() {
    for pre in ["xs.len()==0", "xs.len()==1"] {
        let err = verify(&source(UPDATE, &format!("requires {{ {pre} }}"), "")).unwrap_err();
        assert!(err.contains("preconditions"), "{err}");
    }
}

fn reject(change: impl FnOnce(&mut Method, usize, u32)) {
    let mut p = sample();
    let plan = recognize(&p, &p.methods[0]).unwrap();
    let (at, index) = (plan.at, plan.index);
    change(&mut p.methods[0], at, index);
    assert!(recognize(&p, &p.methods[0]).is_none());
}

fn body(m: &mut Method, at: usize) -> &mut Code {
    let Step::While(_, steps) = &mut m.code[at] else {
        panic!("missing fold")
    };
    steps
}

#[test]
fn only_a_content_preserving_fixed_byte_copy_belongs_in_the_fold() {
    let mut p = crate::soroban::build(&distribution()).unwrap();
    let id = p.methods.iter().position(|m| m.name == "claim").unwrap();
    let at = recognize(&p, &p.methods[id]).unwrap().at;
    let original = body(&mut p.methods[id], at)
        .iter()
        .find_map(|s| match s {
            Step::Call(c) if c.op == Op::FreshBytes => Some(c.clone()),
            _ => None,
        })
        .unwrap();
    let fixed = Ty::Array(Box::new(Ty::U8), 64);
    assert_eq!(original.args.as_slice(), std::slice::from_ref(&fixed));
    assert_eq!(original.ret, fixed);
    for (op, args, ret) in [
        (
            Op::FreshBytes,
            vec![fixed.clone()],
            Ty::Array(Box::new(Ty::U8), 63),
        ),
        (
            Op::FreshBytes,
            vec![fixed.clone(), fixed.clone()],
            fixed.clone(),
        ),
        (Op::FreshBytes, vec![Ty::Bytes], Ty::Bytes),
        (Op::FreshVector, vec![fixed.clone()], fixed),
    ] {
        let mut candidate = p.methods[id].clone();
        let call = body(&mut candidate, at)
            .iter_mut()
            .find(|step| matches!(step, Step::Call(c) if c == &original))
            .unwrap();
        *call = Step::Call(Call { op, args, ret });
        assert!(recognize(&p, &candidate).is_none());
    }
}

#[test]
fn a_different_control_cursor_snapshot_or_element_cannot_match() {
    reject(|m, at, _| m.code[at - 7] = Step::Get(0));
    reject(|m, at, _| m.code[at + 1] = Step::Return);
    reject(|m, at, _| {
        m.code.remove(at - 7);
    });
    reject(|m, at, _| m.code[at - 5] = Expr::literal(Ty::U32, 1).code.remove(0));
    reject(|m, at, i| m.code[at - 3] = Step::Get(i));
    reject(|m, at, _| {
        let Step::While(test, _) = &mut m.code[at] else {
            unreachable!()
        };
        test.clear();
    });
    reject(|m, at, _| body(m, at)[1] = Expr::literal(Ty::U32, 0).code.remove(0));
    reject(|m, at, _| {
        let steps = body(m, at);
        let pos = steps.len() - 4;
        steps[pos] = Expr::literal(Ty::U32, 2).code.remove(0);
    });
    reject(|m, at, _| {
        let steps = body(m, at);
        let host = steps
            .iter_mut()
            .find(|s| matches!(s, Step::Call(c) if opaque(c)))
            .unwrap();
        *host = Step::Drop;
    });
}

#[test]
fn an_approved_host_name_cannot_hide_a_different_signature() {
    for changed_output in [true, false] {
        reject(|m, at, _| {
            let host = body(m, at)
                .iter_mut()
                .find_map(|s| match s {
                    Step::Call(c) if opaque(c) => Some(c),
                    _ => None,
                })
                .unwrap();
            if changed_output {
                host.ret = Ty::BytesN(31);
            } else {
                host.args.push(Ty::U32);
            }
        });
    }
}

#[test]
fn scratch_cannot_escape_even_through_a_local_block_or_conditional() {
    reject(|m, at, i| m.code.insert(at + 2, Step::Block(vec![Step::Get(i)])));
    reject(|m, at, i| {
        m.code
            .insert(at + 2, Step::If(vec![Step::Get(i + 2)], vec![]))
    });
    reject(|m, _, _| m.code.push(Step::While(vec![], vec![])));
    reject(|m, at, _| {
        let Step::Get(src) = m.code[at - 7] else {
            unreachable!()
        };
        m.code.insert(at - 8, Step::Set(src));
    });
    reject(|m, at, i| body(m, at).insert(4, Step::Set(i)));
    reject(|m, at, i| {
        body(m, at).splice(
            4..4,
            [Step::If(vec![Step::Set(i + 3)], vec![]), Step::Get(i + 3)],
        );
    });
    reject(|m, at, _| body(m, at).insert(4, Step::Leave(0)));
    reject(|m, at, _| body(m, at).insert(4, Step::Invoke("indirect".into())));
}

#[test]
fn unrecognized_hosts_returns_and_stateful_updates_need_an_explicit_bound() {
    let mut declarations = crate::compile(&source(UPDATE, "", ""), true)
        .unwrap()
        .checks
        .unwrap()
        .contracts;
    for extra in [
        "e.storage().instance().set(&1u32,&part);",
        "let _ = e.ledger().sequence();",
        "if part == state.to_bytes() { break; }",
        "if part == state.to_bytes() { return part; }",
        "let _ = e.crypto().keccak256(&Bytes::new(&e));",
    ] {
        let src = source(&format!("{extra}{UPDATE}"), "", "");
        let err = crate::compile(&src, true)
            .err()
            .expect("accepted a different loop");
        assert!(err.contains("finite loop bound"), "{extra}: {err}");
        let changed = crate::compile_unverified(&src).unwrap();
        declarations[0].typed = Some(src);
        let err = crate::verifier::verify(&changed.wasm, &declarations, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("finite loop bound"), "{extra}: {err}");
    }
}

#[test]
fn induction_checks_the_actual_cursor_and_payload_even_after_recognition() {
    for (kind, mutate) in ["base", "test", "step", "frame"].into_iter().enumerate() {
        let p = sample();
        let m = &p.methods[0];
        let mut plan = recognize(&p, m).unwrap();
        let mut init = plan.init.to_vec();
        let mut test = plan.test.clone();
        let mut body = plan.body.clone();
        match kind {
            0 => init[2] = Expr::literal(Ty::U32, 1).code.remove(0),
            1 => {
                let Step::Call(c) = &mut test[2] else {
                    unreachable!()
                };
                c.op = Op::Arithmetic("<=".into());
            }
            2 => {
                let at = body.len() - 4;
                body[at] = Expr::literal(Ty::U32, 0).code.remove(0);
            }
            _ => body[1] = Expr::literal(Ty::U32, 0).code.remove(0),
        }
        plan.init = &init;
        plan.test = &test;
        plan.body = &body;
        let err = plan.prove(&p, m).unwrap_err();
        assert!(err.contains(mutate), "{mutate}: {err}");
    }
}

#[test]
fn all_obligations_replay_against_the_lifted_contract() {
    let mut p = sample();
    let wasm = crate::compile_unverified(&source(UPDATE, "", ""))
        .unwrap()
        .wasm;
    backend::decode(&mut p, &wasm).unwrap();
    let m = &p.methods[0];
    let proof = units(&p, &[m]).unwrap();
    assert_eq!(proof.len(), 1);
    assert_eq!(proof[0].method.code, m.code);
    assert_eq!(proof[0].induction.len(), 5);
    for (name, query) in &proof[0].induction {
        let solver = z3::Solver::new();
        solver.assert(query);
        assert_eq!(solver.check(), z3::SatResult::Unsat, "{name}");
    }
}
