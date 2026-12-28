//! Isolate copy elimination from physical local allocation. These tests
//! include control-flow joins, even for incoming uninitialized IR slots.
use super::*;
use Step::{Block, Bounded, Drop, Get, If, Set};

fn rewrite(code: Code) -> Code {
    let mut m = Method {
        name: "copy".into(),
        locals: vec![Ty::U32; 135],
        code,
        rules: vec![],
        sum_source: None,
        iteration: None,
    };
    m.locals[2] = Ty::Bool;
    route(&mut m, 3);
    m.code
}

#[test]
fn aliases_inside_a_branch_are_local_and_need_a_dominating_read() {
    let yes = vec![Get(0), Set(3), Get(3), Set(5), Get(5)];
    let no = vec![Get(1), Set(3), Get(3)];
    let work = If(yes.clone(), no.clone());
    assert_eq!(
        rewrite(vec![Get(2), work.clone()]),
        [Get(2), If(vec![Get(0)], vec![Get(1)])]
    );
    // Retain every read of the joined slot, even in either arm.
    assert_eq!(
        rewrite(vec![Get(2), work, Drop, Get(3)]),
        [Get(2), If(vec![Get(0), Set(3), Get(0)], no), Drop, Get(3)]
    );
    let expr = vec![
        Get(0),
        Set(3),
        Get(2),
        If(vec![Get(1), Set(0), Get(3)], vec![Get(3)]),
    ];
    assert_eq!(rewrite(expr.clone()), expr);
}

#[test]
fn loop_edges_and_writes_keep_earlier_snapshots() {
    let body = vec![Get(3), Get(1), Set(0), Get(0), Set(4), Get(4)];
    let iter = Bounded(vec![Get(2)], body, 4);
    // The second copy is fresh this iteration and resolves to slot one.
    let compact = Bounded(vec![Get(2)], vec![Get(3), Get(1), Set(0), Get(1)], 4);
    assert_eq!(
        rewrite(vec![Get(0), Set(3), iter, Drop, Get(3)]),
        [Get(0), Set(3), compact, Drop, Get(3)]
    );
    let exit = Block(vec![Get(0), Set(3), Get(3), Step::Leave(0)]);
    assert_eq!(rewrite(vec![exit]), [Block(vec![Get(0), Step::Leave(0)])]);
    let call = Step::Invoke("perform".into());
    // Copies and unused reads can disappear. A call with an unread
    // result still executes at the same point.
    assert_eq!(
        rewrite(vec![
            call.clone(),
            Set(3),
            Get(1),
            Set(4),
            Get(4),
            Drop,
            Get(0)
        ]),
        [call, Set(3), Get(0)]
    );
}

#[test]
fn operands_retain_their_types_parameters_and_encoding_width() {
    for seq in [
        vec![Get(2), Set(3), Get(3)],
        vec![Get(0), Set(1), Get(1)],
        vec![Get(128), Set(3), Get(3)],
        vec![Get(0), Set(3), Get(1), Set(0), Get(3)],
        vec![Get(0), Set(3), Get(3), Set(3), Get(1), Set(0), Get(3)],
    ] {
        assert_eq!(rewrite(seq.clone()), seq);
    }
    assert_eq!(rewrite(vec![Get(3), Set(128), Get(128)]), [Get(3)]);
}

#[test]
fn a_checked_option_feeds_its_branch_without_retesting_the_saved_value() {
    let mk = |op: Op, args: Vec<Ty>, ret: Ty| Step::Call(Call { op, args, ret });
    let typed = |t: Ty| {
        let option = Ty::Option(Box::new(t.clone()));
        let wrap = mk(Op::Wrap, vec![t], option.clone());
        let absent = mk(Op::Literal("0".into()), vec![], option.clone());
        let test = mk(Op::IsSome, vec![option], Ty::Bool);
        vec![
            Get(2),
            If(vec![Get(0), wrap], vec![absent]),
            Set(3),
            Get(3),
            test,
        ]
    };
    let mut prefix = typed(Ty::U32);
    let yes = vec![
        Get(3),
        mk(Op::Unwrap, vec![Ty::Option(Box::new(Ty::U32))], Ty::U32),
    ];
    let no = vec![Get(1)];
    let mut original = prefix.clone();
    original.extend([If(yes.clone(), no.clone()), Drop, Get(3)]);
    let mut m = Method {
        name: "present".into(),
        locals: vec![Ty::U32, Ty::U32, Ty::Bool, Ty::Option(Box::new(Ty::U32))],
        code: original,
        rules: vec![],
        iteration: None,
        sum_source: None,
    };
    route(&mut m, 3);
    let If(a, b) = &mut prefix[1] else {
        unreachable!()
    };
    a.push(Set(3));
    a.extend(yes.clone());
    b.push(Set(3));
    b.extend(no.clone());
    prefix.truncate(2);
    prefix.extend([Drop, Get(3)]);
    assert_eq!(m.code, prefix);

    let reject = |mut c: Code| {
        let original = c.clone();
        let (mut left, mut right) = (yes.clone(), no.clone());
        assert!(!join_option(&mut c, &mut left, &mut right));
        assert_eq!((c, left, right), (original, yes.clone(), no.clone()));
    };
    reject(typed(Ty::Val));
    reject(vec![]);
    let mut c = typed(Ty::U32);
    c[3] = Get(2);
    reject(c);
    let mut c = typed(Ty::U32);
    if let If(_, none) = &mut c[1] {
        none.insert(0, Get(1));
        none.insert(1, Drop);
    }
    reject(c);
    let mut c = typed(Ty::U32);
    if let If(present, _) = &mut c[1] {
        present[1] = mk(
            Op::Representation,
            vec![Ty::U32],
            Ty::Option(Box::new(Ty::U32)),
        );
    }
    reject(c);
    let mut c = typed(Ty::U32);
    c[4] = mk(
        Op::IsSome,
        vec![Ty::LocalOption(Box::new(Ty::U32))],
        Ty::Bool,
    );
    reject(c);
    let mut c = typed(Ty::U32);
    if let If(_, none) = &mut c[1] {
        none[0] = mk(Op::Literal("0".into()), vec![], Ty::Void);
    }
    reject(c);
}
