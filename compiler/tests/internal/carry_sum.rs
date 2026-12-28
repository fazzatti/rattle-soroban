//! Check the compiler-only matcher against the original typed expansion.
//! Source-level effects and malformed intermediate forms are separate
//! from the instruction and import proofs in compiler_proofs/wide/carry.
use super::*;

const HEADER: &str = "#![dialect(Rust)]\n#![soroban]\n";

fn parts(code: &[Step]) -> Vec<(bool, CarryPart)> {
    let mut found = vec![];
    for step in code {
        match step {
            Step::Call(Call {
                op: Op::CarrySum { subtract, part },
                ..
            }) => {
                found.push((*subtract, *part));
            }
            Step::Block(inner) => found.extend(parts(inner)),
            Step::Bounded(a, b, _) | Step::If(a, b) => {
                found.extend(parts(a));
                found.extend(parts(b));
            }
            _ => {}
        }
    }
    found
}

fn expansion() -> (Vec<Ty>, Code) {
    let mut p = crate::soroban::build(&format!(
        "{HEADER}#[contract] pub fn pair(a:u64,b:u64,c:bool)->(u64,bool){{a.carrying_add(b,c)}}"
    ))
    .unwrap();
    let m = p.methods.pop().unwrap();
    assert!(parts(&m.code).is_empty());
    let at = m
        .code
        .iter()
        .position(|s| {
            matches!(s,
                Step::Call(Call{op:Op::Arithmetic(op),..}) if op=="wrapping_add"
            )
        })
        .unwrap()
        - 2;
    let code = m.code[at..at + 13].to_vec();
    assert!(matches!(
        &code[12],
        Step::Call(Call {
            op: Op::Pack(_),
            ..
        })
    ));
    (m.locals, code)
}

fn optimize(code: &mut Code, locals: &[Ty]) {
    let mut reads = vec![0; locals.len()];
    let mut writes = vec![0; locals.len()];
    assert!(count(code, &mut writes, &mut reads));
    rewrite(code, locals, &writes, &reads, 3);
}

fn call(step: &mut Step) -> &mut Call {
    let Step::Call(c) = step else {
        panic!("expected a typed operation")
    };
    c
}

#[test]
fn altered_operations_branches_snapshots_or_escaping_intermediates_do_not_match() {
    let (locals, original) = expansion();
    let Set(tmp) = original[6] else {
        unreachable!()
    };
    let mut nested = vec![Step::Block(vec![Step::If(original.clone(), vec![])])];
    optimize(&mut nested, &locals);
    assert_eq!(parts(&nested), [(false, CarryPart::Pair)]);
    for case in 0..18 {
        let mut code = original.clone();
        match case {
            0 => call(&mut code[2]).op = Op::Arithmetic("wrapping_mul".into()),
            1 => call(&mut code[5]).op = Op::Arithmetic("wrapping_sub".into()),
            2 => call(&mut code[10]).op = Op::Arithmetic(">".into()),
            3 => call(&mut code[10]).ret = Ty::U64,
            4 => call(&mut code[2]).args[1] = Ty::U32,
            5 => call(&mut code[2]).ret = Ty::I64,
            6 => call(&mut code[12]).op = Op::Pack(vec!["number".into(), "flag".into()]),
            7 => code[9] = code[1].clone(),
            8 => code[3] = Get(0),
            9 => code[7] = Get(0),
            10 => code.extend([Get(tmp), Step::Drop]),
            11 => code.extend([Get(0), Set(tmp)]),
            12 => {
                let Step::If(one, zero) = &mut code[4] else {
                    unreachable!()
                };
                std::mem::swap(one, zero);
            }
            13 => code[12] = Set(2),
            _ => {
                let Step::If(yes, or) = &mut code[11] else {
                    unreachable!()
                };
                match case {
                    14 => or.push(Step::Return),
                    15 => *yes = Expr::literal(Ty::Bool, 0).code,
                    16 => call(&mut or[2]).op = Op::Arithmetic("!=".into()),
                    _ => {
                        let Step::If(bit, _) = &mut or[3] else {
                            unreachable!()
                        };
                        *bit = vec![Get(2)];
                    }
                }
            }
        }
        let wanted = code.clone();
        optimize(&mut code, &locals);
        assert_eq!(code, wanted, "altered expansion {case}");
    }
}

#[test]
fn only_exact_field_projections_are_elided_and_writes_follow_all_operand_reads() {
    let (locals, original) = expansion();
    let pair = Ty::Tuple(vec![Ty::U64, Ty::Bool]);
    for (key, input, ret, expected) in [
        ("0", pair.clone(), Ty::U64, Some(CarryPart::Low)),
        ("1", pair.clone(), Ty::Bool, Some(CarryPart::High)),
        ("0", pair.clone(), Ty::Bool, None),
        ("1", Ty::U32, Ty::Bool, None),
        ("2", pair, Ty::U64, None),
    ] {
        let mut code = original.clone();
        code.push(Step::Call(Call {
            op: Op::Field(key.into()),
            args: vec![input],
            ret,
        }));
        optimize(&mut code, &locals);
        assert_eq!(
            parts(&code),
            expected.map(|p| (false, p)).into_iter().collect::<Vec<_>>()
        );
    }
    // Reuse two input slots for the outputs to make any early write
    // visible on the second projection. A user parameter may never be
    // treated as a discardable temporary.
    let (Get(low), Get(flag)) = (&original[0], &original[3]) else {
        unreachable!()
    };
    let mut code = original[..12].to_vec();
    code.extend([Set(*flag), Set(*low)]);
    let mut rejected = code.clone();
    rejected[13] = Set(0);
    let old = rejected.clone();
    optimize(&mut rejected, &locals);
    assert_eq!(rejected, old);
    optimize(&mut code, &locals);
    assert_eq!(
        parts(&code),
        [(false, CarryPart::Low), (false, CarryPart::High)]
    );
    assert_eq!(&code[0..3], &code[4..7]);
    assert_eq!(&code[8..], &[Set(*flag), Set(*low)]);
}

#[test]
fn observing_relative_handles_through_a_helper_keeps_the_original_allocations() {
    let mut p = crate::soroban::build(
        r#"#![no_std]
        use soroban_sdk::{contract,contractimpl,Bytes,Env};
        fn flag(a:u64,b:u64,c:bool)->bool {a.carrying_add(b,c).1}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn observed(e:Env,a:u64,b:u64,c:bool)->(bool,u64){
                let before=Bytes::new(&e).to_val().get_payload();
                let v=flag(a,b,c);
                (v,Bytes::new(&e).to_val().get_payload()-before)
            }
            pub fn separate(a:u64,b:u64,c:bool)->bool {a.borrowing_sub(b,c).1}
        }"#,
    )
    .unwrap();
    super::super::simplify(&mut p);
    let get = |id: &str| &p.methods.iter().find(|m| m.name == id).unwrap().code;
    assert_eq!(parts(get("separate")), [(true, CarryPart::High)]);
    assert!(parts(get("flag")).is_empty());
    let wraps = get("flag").iter().filter(
        |s| matches!(s, Step::Call(Call { op: Op::Arithmetic(op), .. }) if op=="wrapping_add"),
    );
    assert_eq!(wraps.count(), 2);
}

fn verify(body: &str) {
    let source = format!("{HEADER}{body}");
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
}

#[test]
fn endpoint_identity_includes_the_flag_and_a_wrong_claim_is_falsifiable() {
    for method in ["carrying_add", "borrowing_sub"] {
        let body = format!(
            "#[contract] pub fn all(a:u128)->(u128,bool)
            ensures{{result.0==a && result.1}}
            {{a.{method}(u128::MAX,true)}}"
        );
        verify(&body);
        let bad = crate::compile(
            &format!("{HEADER}{}", body.replace("&& result.1", "&& !result.1")),
            true,
        )
        .unwrap();
        let why = bad
            .checks
            .unwrap()
            .verify_wasm(&bad.wasm, None, None)
            .unwrap_err();
        assert!(why.to_string().contains("ensures"), "{why}");
    }
}

#[test]
fn scalar_flag_helper_and_final_pair_can_read_a_live_local_slice() {
    verify(
        r#"
        fn flag(x:u32)->bool { x.borrowing_sub(u32::MAX,true).1 }
        #[contract] pub fn both(x:u32)->(u32,bool) ensures{result.0==x && result.1} {
            let row=[x,u32::MAX];
            let view=&row[..];
            let bit=flag(view[0]);
            view[0].carrying_add(view[1],bit)
        }"#,
    );
}

#[test]
fn operands_execute_once_before_projection_including_effects_and_traps() {
    verify(
        r#"#[contract] pub fn capture()->bool ensures{result}{
        let mut order=0u32;
        let (lo,flag)=({order=order*10+1; 0u128}).borrowing_sub(
            {order=order*10+2; u128::MAX},
            {order=order*10+3; true}
        );
        order==123 && flag && lo==0
    }"#,
    );
    verify(
        r#"#[contract] pub fn low(n:u32)->u32 traps_if{n==0} ensures{result==0}{
        let (lo,_)=u32::MAX.carrying_add(0,0u32/n==0);
        lo
    }"#,
    );
    verify(
        r#"#[contract] pub fn high(n:u32)->bool traps_if{n==0} ensures{result}{
        let (_,flag)=0u32.borrowing_sub(0u32/n,true);
        flag
    }"#,
    );
    for expression in [
        "0i32.carrying_add(1,true)",
        "0i64.borrowing_sub(1,false)",
        "1u32.carrying_add(2u64,false)",
        "1u32.borrowing_sub(2,1u32)",
    ] {
        let src = format!("{HEADER}#[contract] pub fn invalid(){{let _={expression};}}");
        assert!(crate::compile_unverified(&src).is_err(), "{expression}");
    }
}

#[test]
fn discarding_both_fields_keeps_operand_effects_and_a_single_validating_operation() {
    for (method, subtract) in [("carrying_add", false), ("borrowing_sub", true)] {
        let body = format!(
            "#[contract] pub fn discard(a:u64,b:u64,c:bool,d:u32)->u32
             traps_if {{d==0}} ensures {{result==123}} {{
                 let mut n=0u32;
                 let (_,_) = ({{n=n*10+1;a}}).{method}(
                     {{n=n*10+2; b}},
                     {{n=n*10+3; c ^ (0u32/d==0)}}
                 );
                 n
             }}"
        );
        verify(&body);
        let mut p = crate::soroban::build(&format!("{HEADER}{body}")).unwrap();
        super::super::simplify(&mut p);
        assert_eq!(parts(&p.methods[0].code), [(subtract, CarryPart::Low)]);
        let bad = crate::compile(
            &format!(
                "{HEADER}{}",
                body.replace("traps_if {d==0}", "traps_if {d==1}")
            ),
            true,
        )
        .unwrap();
        let why = bad
            .checks
            .unwrap()
            .verify_wasm(&bad.wasm, None, None)
            .unwrap_err();
        assert!(why.to_string().contains("traps_if"), "{why}");
    }
}
