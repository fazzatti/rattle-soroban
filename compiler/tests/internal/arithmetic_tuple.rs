use super::*;

fn field(ty: &Ty, op: Op) -> Call {
    let checked = matches!(op, Op::Optional(_));
    Call {
        op,
        args: vec![ty.clone(); 2],
        ret: if checked {
            ty.clone().optional()
        } else {
            ty.clone()
        },
    }
}

fn sequence(ty: &Ty, ops: &[Op]) -> Code {
    let mut code = Vec::new();
    let mut returns = Vec::new();
    for op in ops {
        let item = field(ty, op.clone());
        returns.push(item.ret.clone());
        code.extend([Step::Get(4), Step::Get(7), Step::Call(item)]);
    }
    code.push(Step::Call(Call {
        op: Op::Pack(vec![]),
        args: returns.clone(),
        ret: Ty::Tuple(returns),
    }));
    code
}

fn check(op: &str) -> Op {
    Op::Optional(Optional::Arithmetic(op.into()))
}

#[test]
fn only_exact_immutable_word_pairs_can_share_limb_reads() {
    let mut space = linear::Space::default();
    let code = sequence(&Ty::I128, &[check("+"), check("-"), check("*")]);
    let inspect = |code: &[Step]| detect(&code[..2], &code[2..], &space);
    let group = inspect(&code).unwrap();
    assert_eq!(group.width(), code.len() - 2);
    assert_eq!(group.high_products(), 1);
    let mut lifted = code[..2].to_vec();
    let pack = group.restore(&mut lifted, false, false).unwrap().clone();
    lifted.push(Step::Call(pack));
    assert_eq!(lifted, code);
    assert!(group.restore(&mut vec![], false, false).is_err());
    for (address, predicate) in [(true, false), (false, true)] {
        assert!(group
            .restore(&mut code[..2].to_vec(), address, predicate)
            .is_err());
    }
    assert!(detect(&code[..1], &code[2..], &space).is_none());
    assert!(detect(&code[..2], &code[3..], &space).is_none());
    for (at, step) in [
        (3, Step::Get(7)),
        (4, Step::Get(4)),
        (4, Step::Set(7)),
        (3, Step::Drop),
        (5, code[2].clone()),
        (5, Step::Call(field(&Ty::U128, check("+")))),
        (
            5,
            Step::Call(field(&Ty::I128, Op::Arithmetic("min".into()))),
        ),
        (5, Step::Call(field(&Ty::I128, Op::Unwrap))),
        (9, Step::Drop),
    ] {
        let mut changed = code.clone();
        changed[at] = step;
        assert!(inspect(&changed).is_none());
    }
    for ty in [Ty::U32, Ty::I256, Ty::U256, Ty::I16] {
        assert!(inspect(&sequence(&ty, &[check("+"), check("-")])).is_none());
    }
    for ops in [
        vec![check("+")],
        vec![check("/"), check("%")],
        vec![check("*"), Op::Arithmetic("saturating_mul".into())],
    ] {
        assert!(inspect(&sequence(&Ty::U128, &ops)).is_none());
    }
    for change in 0..5 {
        let mut changed = code.clone();
        let Step::Call(pack) = &mut changed[9] else {
            unreachable!()
        };
        match change {
            0 => pack.op = Op::Pack(vec!["a".into()]),
            1 => pack.ret = Ty::I128,
            2 => pack.args.reverse(),
            3 => {
                pack.args[0] = Ty::U128;
                pack.ret = Ty::Tuple(pack.args.clone());
            }
            _ => pack.args.clear(),
        }
        if change == 2 {
            // Equal Option<i128> fields would conceal an arity change.
            pack.args.pop();
            pack.ret = Ty::Tuple(pack.args.clone());
        }
        assert!(inspect(&changed).is_none());
    }
    space.observes_handles = true;
    assert!(detect(&code[..2], &code[2..], &space).is_none());
}

#[test]
fn mixed_checked_wrapping_and_saturating_members_replay_every_source_call() {
    let mut p = crate::soroban::build(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn add(a:i64,b:i64)->(Option<i64>,i64,i64){
    (a.checked_add(b),a.wrapping_add(b),a.saturating_add(b))
}
#[contract]pub fn sub(a:u128,b:u128)->(Option<u128>,u128,u128){
    (a.checked_sub(b),a.wrapping_sub(b),a.saturating_sub(b))
}
#[contract]pub fn scale(a:i128,b:i128)->(Option<i128>,i128,i128){
    (a.checked_mul(b),a.wrapping_mul(b),a.saturating_mul(b))
}
#[contract]pub fn ratio(a:i64,b:i64)->(Option<i64>,Option<i64>){
    (a.checked_div(b),a.checked_rem(b))
}
#[contract]pub fn sizes(a:i128,b:i128)->(i128,i128,i128){
    (a.saturating_add(b),a.saturating_sub(b),a.saturating_mul(b))
}
#[contract]pub fn separate(a:u128,b:u128)->(u128,u128){
    (a.wrapping_sub(b),b.wrapping_sub(a))
}"#,
    )
    .unwrap();
    let before = p.methods.clone();
    let (bytes, layout) = encode(&p).unwrap();
    let mut groups = layout
        .helpers
        .iter()
        .filter_map(|h| match h {
            Helper::ArithmeticTuple(t) => Some((t.width(), t.high_products())),
            _ => None,
        })
        .collect::<Vec<_>>();
    groups.sort();
    assert_eq!(groups, [(5, 0), (8, 0), (8, 0), (8, 0), (8, 2)]);
    assert!(layout.helpers.contains(&Helper::MulHigh));
    decode(&mut p, &bytes).unwrap();
    for (method, original) in p.methods.iter().zip(before) {
        assert_eq!(method.code, original.code);
    }
}

#[test]
fn masked_shift_suffixes_require_the_same_source_width_and_count() {
    let ty = Ty::I128;
    let space = linear::Space::default();
    let mut code = sequence(
        &ty,
        &[Op::Arithmetic("&".into()), Op::Arithmetic("^".into())],
    );
    code.pop();
    let distance = code.len() + 1;
    for left in [false, true] {
        code.extend([Step::Get(4), Step::Get(8)]);
        code.extend(shift(&ty, left));
    }
    code.push(Step::Call(Call {
        op: Op::Pack(vec![]),
        args: vec![ty.clone(); 4],
        ret: Ty::Tuple(vec![ty.clone(); 4]),
    }));
    let inspect = |s: &[Step]| detect(&s[..2], &s[2..], &space);
    let group = inspect(&code).unwrap();
    assert_eq!(group.distance(), Some(distance - 2));
    assert_eq!(group.width(), code.len() - 2);
    let mut before = code[..2].to_vec();
    before.push(Step::Get(8));
    let pack = group.restore(&mut before, false, false).unwrap().clone();
    before.push(Step::Call(pack));
    assert_eq!(before, code);
    assert!(group.restore(&mut vec![Step::Drop], false, false).is_err());
    for (i, s) in [
        (6, Step::Get(7)),
        (7, Step::Get(4)),
        (7, Step::Get(7)),
        (8, Expr::literal(Ty::U32, 63).code.pop().unwrap()),
        (9, Step::Drop),
        (10, Step::Drop),
        (12, Step::Get(9)),
        (15, code[10].clone()),
        (13, code[5].clone()),
    ] {
        let mut wrong = code.clone();
        wrong[i] = s;
        assert!(inspect(&wrong).is_none(), "step {i}");
    }
    for end in 9..code.len() {
        assert!(inspect(&code[..end]).is_none());
    }
}
#[test]
fn a_shift_count_copy_survives_relocation_and_the_original_calls_lift_in_order() {
    let mut p = crate::soroban::build(
        r"#![dialect(Rust)]
#![soroban]
#[contract] pub fn mixed(a:u64,b:u64,d:u32)->(u64,u64,u64){
    let by=d; (a|b,a^b,a.wrapping_shr(by))
}",
    )
    .unwrap();
    let original = p.methods[0].code.clone();
    let (bytes, layout) = encode(&p).unwrap();
    assert!(layout
        .helpers
        .iter()
        .any(|h| matches!(h, Helper::ArithmeticTuple(_)) && h.argc() == 3));
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
}
