use super::*;

fn program(s: &str) -> Program {
    crate::soroban::build(&format!("#![dialect(Rust)]\n#![soroban]\n{s}")).unwrap()
}

fn plans(p: &Program) -> BTreeMap<&str, Space> {
    p.methods
        .iter()
        .map(|m| m.name.as_str())
        .zip(Space::plans(p))
        .collect()
}

#[test]
fn scalar_local_reads_complement_the_fixed_sort_plan_in_both_modes() {
    for goal in [
        crate::OptimizationGoal::Cpu,
        crate::OptimizationGoal::Memory,
    ] {
        let mut window =
            crate::soroban::build(include_str!("../parity/windows/contract.rt")).unwrap();
        window.defs.optimization = goal;
        let mut sort =
            crate::soroban::build(include_str!("../parity/assembly/contract.rt")).unwrap();
        sort.defs.optimization = goal;
        for p in [&mut window, &mut sort] {
            frontend::constants::simplify(p);
            forward_rows(p);
        }
        let windows = plans(&window);
        assert!(windows["fees"].enabled && !windows["fees"].fixed);
        let sorted = plans(&sort);
        assert!(sorted["rank"].fixed);
        assert!(sorted["by_fee"].fixed);
        roundtrip(window);
        let before = sort.methods.clone();
        let wasm = emit(&sort).unwrap();
        lift::decode(&mut sort, &wasm).unwrap();
        // The two fixed kernels replay literally. The separate cached-key
        // algorithm expands its outer sort pass into disjoint snapshots.
        for name in ["rank", "by_fee", "cached"] {
            let at = before.iter().position(|m| m.name == name).unwrap();
            let mut expected = before[at].code.clone();
            if name == "cached" {
                let (pc, replacement) = expected
                    .iter()
                    .enumerate()
                    .find_map(|(pc, step)| {
                        if let Step::Bounded(guard, body, count) = step {
                            if body.iter().any(|step| matches!(step, Step::Bounded(..))) {
                                return Some((pc, unroll(guard, body, *count)));
                            }
                        }
                        None
                    })
                    .unwrap();
                expected.splice(pc..=pc, replacement);
            }
            assert_eq!(sort.methods[at].code, expected, "{name}");
        }
    }
}

fn roundtrip(mut p: Program) {
    let before = p.methods.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    for (a, b) in before.iter().zip(&p.methods) {
        assert_eq!(a.code, b.code, "{}", a.name);
    }
}

#[test]
fn ordinary_typed_sdk_effects_are_never_buffered() {
    let p = program(
        r#"
    use core::num::NonZeroU32;
    use soroban_sdk::{Address,Env,contract,contractimpl,contracterror,contractevent};
    #[contracterror]
    #[repr(u32)]
    pub enum Problem { Empty=1 }
    #[contractevent(topics=["rank"],data_format="single-value")]
    pub struct Update {#[topic]pub key:Address,pub amount:u32}
    #[contract]pub struct C;
    #[contractimpl]
    impl C {
        pub fn store(e:Env,key:Address,a:u32,b:u32,c:u32)->Result<u32,Problem>{
            key.require_auth();
            let row=[a,b,c].map(NonZeroU32::new);
            if row.iter().any(Option::is_none){return Err(Problem::Empty);}
            let amount=ordinal(row.map(Option::unwrap),0).get();
            e.storage().persistent().set(&key,&amount);
            Update{key,amount}.publish(&e);
            Ok(amount)
        }
        pub fn local(a:u32,b:u32,c:u32)->u32 { ordinal([a,b,c],1) }
    }
    fn ordinal<T:Ord+Copy,const N:usize>(row:[T;N],i:u32)->T {
        let mut sorted=row;
        sorted.sort_unstable();
        sorted[i as usize]
    }
    "#,
    );
    let space = plans(&p);
    assert!(space.values().all(|s| s.fixed && s.inputs.is_empty()));
    assert_eq!(space["store"].bytes(), 3 * 3 * 8);
    let calls = p
        .methods
        .iter()
        .find(|m| m.name == "store")
        .unwrap()
        .code
        .iter()
        .filter_map(|s| match s {
            Step::Call(c)
                if matches!(c.op, Op::Storage(..) | Op::Event(_))
                    || matches!(&c.op,Op::Host(name) if name=="require_auth") =>
            {
                Some(c)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 3);
    for c in calls {
        assert!(matches!(space["store"].helper(c), Helper::Typed(_)));
    }
    roundtrip(p);
}

#[test]
fn all_callers_must_agree_and_leaf_storage_follows_the_largest_root() {
    let mut p = program(
        r#"
    fn leaf(pair:[u32;2])->u32{let sorted=pair.map(|x| x^1);sorted[1]}
    #[contract]pub fn first(a:u32)->u32{leaf([a,1])}
    #[contract]pub fn second(a:u32)->u32{let row=[a,2];leaf(row.map(|x|x^3))}
    "#,
    );
    let spaces = plans(&p);
    assert!(spaces.values().all(|s| s.fixed));
    assert_eq!(spaces["first"].bytes(), 16);
    assert_eq!(spaces["second"].bytes(), 32);
    assert_eq!(spaces["leaf"].offsets[0], (32, 2));
    assert_eq!(spaces["leaf"].bytes(), 48);
    let first = p.methods.iter().position(|m| m.name == "first").unwrap();
    let before = p.methods[first].code.clone();
    for step in [
        Step::Result,
        Step::While(vec![], vec![]),
        Step::Invoke("second".into()),
    ] {
        p.methods[first].code = std::iter::once(step).chain(before.clone()).collect();
        assert!(plans(&p).values().all(|s| !s.fixed));
    }
    p.methods[first].code = before;
    roundtrip(p);
}

#[test]
fn fixed_reads_inside_counted_loops_and_tuple_results_roundtrip() {
    let p = program(
        r#"
    #[contract]pub fn tally(a:u32,b:u32,n:u32)->(u32,u32){
        let row=[a,b];
        let found=row.iter().filter(|&&x|x<n).count() as u32;
        let total=row.iter().fold(0u32,|s,x|s.wrapping_add(*x));
        (found,total)
    }
    "#,
    );
    // The original local-buffer plan already handles the pure method.
    // With authorization it declines, so the fixed plan must take over.
    let first = plans(&p);
    assert!(first["tally"].enabled && !first["tally"].fixed);
    assert!(Frame::inspect(&p, &p.methods[0], false).is_some());
    roundtrip(p);

    let p = program(
        r#"
    use soroban_sdk::Address;
    #[contract]pub fn tally(user:Address,a:u32,b:u32,n:u32)->(u32,u32){
        user.require_auth();
        let row=[a,b];
        let found=row.iter().filter(|&&x|x<n).count() as u32;
        let total=row.iter().fold(0u32,|s,x|s.wrapping_add(*x));
        (found,total)
    }
    "#,
    );
    assert!(plans(&p)["tally"].fixed);
    roundtrip(p);
}

fn packet(n: usize) -> Code {
    let vec = Ty::Vec(Box::new(Ty::U32));
    let mut steps = vec![Step::Get(0); n];
    steps.push(Step::Call(Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32; n],
        ret: vec.clone(),
    }));
    steps.push(Step::Call(Call {
        op: Op::Representation,
        args: vec![vec],
        ret: Ty::Array(Box::new(Ty::U32), n as u32),
    }));
    steps
}

#[test]
fn descriptors_cannot_be_forged_reinterpreted_or_leaked() {
    let mut p = program("#[contract]pub fn run(n:u32)->u32{n}");
    let f = &mut p.methods[0];
    let row = Ty::Array(Box::new(Ty::U32), 2);
    f.locals.extend([row.clone(), Ty::Vec(Box::new(Ty::U32))]);
    let reject = |code: &Code, cyclic| {
        assert!(
            Frame::default()
                .block(&p, &p.methods[0], code, cyclic)
                .is_none(),
            "{code:?}"
        );
    };
    let mut truncated = packet(2);
    truncated.pop();
    truncated.push(Step::Drop);
    reject(&truncated, false);
    let mut bad = packet(2);
    let Step::Call(view) = bad.last_mut().unwrap() else {
        panic!()
    };
    view.ret = Ty::Array(Box::new(Ty::U32), 3);
    reject(&bad, false);
    reject(&vec![Step::Get(1), Step::Drop, Step::Get(0)], false);
    reject(&vec![Step::Get(2), Step::Drop, Step::Get(0)], false);
    reject(&vec![Step::Get(0), Step::Set(1), Step::Get(0)], false);
    reject(&packet(2), true);
    reject(&packet(8193), false);
    for tail in [
        Step::Return,
        Step::Leave(0),
        Step::Set(0),
        Step::Call(Call {
            op: Op::Host("require_auth".into()),
            args: vec![Ty::Address],
            ret: Ty::Void,
        }),
        Step::Call(Call {
            op: Op::Representation,
            args: vec![row.clone()],
            ret: Ty::Vec(Box::new(Ty::U32)),
        }),
    ] {
        let mut code = packet(2);
        code.push(tail);
        reject(&code, false);
    }
}

#[test]
fn caller_and_leaf_must_fit_the_combined_budget() {
    let mut p = program(
        r#"
    fn leaf(pair:[u32;2])->u32{pair[0]}
    #[contract]pub fn run(n:u32)->u32{leaf([n,1])}
    "#,
    );
    let leaf = p.methods.iter_mut().find(|m| m.name == "leaf").unwrap();
    leaf.locals.push(Ty::U32);
    let slot = leaf.locals.len() as u32 - 1;
    let mut oversized = packet(8192);
    oversized[..8192].fill(Step::Get(slot));
    oversized.push(Step::Drop);
    oversized.extend(leaf.code.clone());
    leaf.code = oversized;
    assert!(plans(&p).values().all(|s| !s.fixed));
}

#[test]
fn escaping_aggregates_and_zero_width_backings_are_not_scalar_words() {
    for t in [
        Ty::Array(Box::new(Ty::U32), 0),
        Ty::Slice(Box::new(Ty::I32), 0),
        Ty::Tuple(vec![]),
        Ty::Text(0),
        Ty::Address,
        Ty::Named("UDT".into()),
    ] {
        assert!(!immediate(&t));
        assert!(!row(&Ty::Array(Box::new(t), 2)));
    }
    let mut p = program(
        r#"
        fn leaf(pair:[u32;2])->u32{pair[0]}
        #[contract] pub fn run(n:u32)->u32{leaf([n,n])}
    "#,
    );
    let root = p.methods.iter().find(|m| m.name == "run").unwrap();
    let forged = vec![Step::Get(0), Step::Invoke("leaf".into())];
    assert!(Frame {
        root: true,
        ..Frame::default()
    }
    .block(&p, root, &forged, false)
    .is_none());
    let id = p.methods.iter().position(|m| m.name == "leaf").unwrap();
    p.methods[id].locals[0] = Ty::U32;
    assert!(Frame::inspect(&p, &p.methods[id], true).is_none());
}

#[test]
fn early_iterator_exit_keeps_private_tallies_and_loop_control() {
    let p = program(
        r#"
        use core::num::NonZeroU32;
        fn choose<T:Ord+Copy,const N:usize>(row:[T;N])->Option<T> {
            if N.is_multiple_of(2){return None;}
            row.iter().copied().find(|x|{
                let lower=row.iter().filter(|&v|v<x).count();
                let higher=row.iter().filter(|&v|v>x).count();
                lower<=N/2 && higher<=N/2
            })
        }
        #[contract]pub fn raw(x:u32,y:u32,z:u32)->u32 {choose([x,y,z]).unwrap()}
        #[contract]pub fn checked(x:u32,y:u32,z:u32)->u32 {
            let row=[x,y,z].map(NonZeroU32::new);
            if row.iter().any(Option::is_none){return 0;}
            choose(row.map(Option::unwrap)).unwrap().get()
        }
    "#,
    );
    for (name, s) in plans(&p) {
        assert!(s.fixed && s.inputs.is_empty(), "{name}");
    }
    roundtrip(p);
}

#[test]
fn literal_reads_require_exact_fixed_immediate_words_and_checked_extents() {
    let fixed = Space {
        fixed: true,
        enabled: true,
        ..Space::default()
    };
    let index = |s: &str| Call {
        op: Op::Literal(s.into()),
        args: vec![],
        ret: Ty::U32,
    };
    let array = |t: Ty, n| Ty::Array(Box::new(t), n);
    let get = |a: Ty, t: Ty| {
        Step::Call(Call {
            op: Op::Host("vec_get".into()),
            args: vec![a, Ty::U32],
            ret: t,
        })
    };
    for (t, n, i) in [
        (Ty::I32, 1, 0),
        (Ty::Option(Box::new(Ty::NonZero(Box::new(Ty::U32)))), 2, 1),
        (Ty::U32, 8192, 8191),
    ] {
        let step = get(array(t.clone(), n), t);
        let (_, address) = fixed
            .literal_read(None, &index(&i.to_string()), Some(&step))
            .unwrap();
        assert_eq!(address.offset, 8 * i as u64);
        assert_eq!(address.align, 3);
        assert_eq!(address.memory_index, 0);
    }
    let literal = index("1");
    let read = get(array(Ty::U32, 2), Ty::U32);
    for space in [
        Space {
            enabled: true,
            ..Space::default()
        },
        Space {
            fixed: true,
            ..Space::default()
        },
    ] {
        assert!(space.literal_read(None, &literal, Some(&read)).is_none());
    }
    for wrong in [
        index("2"),
        index("4294967295"),
        index("-1"),
        index("4294967296"),
        index("not_an_index"),
        Call {
            ret: Ty::I32,
            ..literal.clone()
        },
        Call {
            args: vec![Ty::U32],
            ..literal.clone()
        },
        Call {
            op: Op::Representation,
            ..literal.clone()
        },
    ] {
        assert!(fixed.literal_read(None, &wrong, Some(&read)).is_none());
    }
    assert!(fixed.literal_read(None, &literal, None).is_none());
    let a = array(Ty::U32, 2);
    for step in [
        Step::Get(0),
        Step::Call(literal.clone()),
        Step::Call(Call {
            op: Op::Host("vec_put".into()),
            args: vec![a.clone(), Ty::U32],
            ret: Ty::U32,
        }),
        Step::Call(Call {
            op: Op::Host("vec_get".into()),
            args: vec![a.clone(), Ty::I32],
            ret: Ty::U32,
        }),
        Step::Call(Call {
            op: Op::Host("vec_get".into()),
            args: vec![a.clone()],
            ret: Ty::U32,
        }),
        get(a.clone(), Ty::I32),
        get(Ty::Vec(Box::new(Ty::U32)), Ty::U32),
        get(Ty::Slice(Box::new(Ty::U32), 2), Ty::U32),
        get(array(Ty::U32, 0), Ty::U32),
        get(array(Ty::U32, 8193), Ty::U32),
        get(array(Ty::U8, 2), Ty::U8),
        get(array(Ty::Address, 2), Ty::Address),
        get(array(Ty::U64, 2), Ty::U64),
        get(array(a.clone(), 2), a),
    ] {
        assert!(fixed.literal_read(None, &literal, Some(&step)).is_none());
    }
}

#[test]
fn a_full_page_fits_exactly_and_cannot_be_extended_or_observed_as_a_word() {
    let mut frame = Frame::default();
    let pair = packet(2);
    let Step::Call(pack) = &pair[2] else {
        unreachable!()
    };
    let args = [Value::Word; 2];
    frame.space.bytes = 65520;
    assert!(matches!(
        frame.call(pack, &args, false, &mut pair[3..].iter()),
        Some(Value::Array(_))
    ));
    assert_eq!(frame.space.bytes, 65536);
    assert!(frame
        .call(pack, &args, false, &mut pair[3..].iter())
        .is_none());
    assert_eq!(frame.space.offsets.len(), 1);
    assert_eq!(frame.space.offsets[0], (65520, 2));
    let wire = Call {
        op: Op::Wire(Wire::Object),
        args: vec![Ty::U32],
        ret: Ty::Bool,
    };
    let x = Ty::Array(Box::new(Ty::U32), 2);
    for v in [Value::Array(&x), Value::Word] {
        assert!(frame.call(&wire, &[v], false, &mut [].iter()).is_none());
    }
}

#[test]
fn dynamic_views_only_bypass_checks_for_their_exact_immutable_owner() {
    let mut p = program(
        r#"#[contract]pub fn run(a:u32,b:u32,n:u32)->u32{
        let row=[a,b]; let cut=&row[..n as usize]; row[1]^cut[0]
    }"#,
    );
    crate::soroban::frontend::constants::simplify(&mut p);
    let method = &p.methods[0];
    let s = &Space::plans(&p)[0];
    assert!(s.enabled && !s.fixed);
    let (&slot, ty) = s.snapshots.iter().next().unwrap();
    assert_eq!(*ty, Ty::Array(Box::new(Ty::U32), 2));
    let (_, layout) = encode(&p).unwrap();
    assert_eq!(
        layout
            .fixed_reads
            .iter()
            .map(|r| r.offset)
            .collect::<Vec<_>>(),
        [8]
    );
    let ops = &layout.fixed_reads[0].calls;
    let get = Step::Call(ops[1].clone());
    assert!(s
        .literal_read(Some(&Step::Get(slot)), &ops[0], Some(&get))
        .is_some());
    assert!(s
        .literal_read(Some(&Step::Get(0)), &ops[0], Some(&get))
        .is_none());
    assert!(s
        .literal_read(Some(&Step::Drop), &ops[0], Some(&get))
        .is_none());

    // Corrupt one premise at a time. The ordinary checked reader
    // remains available in every one of these layouts.
    let write = method
        .code
        .iter()
        .position(|s| *s == Step::Set(slot))
        .unwrap();
    for extra in [
        Step::Block(vec![Step::Set(slot)]),
        Step::If(vec![], vec![Step::Set(slot)]),
        Step::Bounded(vec![], vec![Step::Set(slot)], 3),
        Step::While(vec![Step::Set(slot)], vec![]),
    ] {
        let mut m = method.clone();
        m.code.push(extra);
        assert!(!snapshots(&m).contains_key(&slot));
    }
    let mut m = method.clone();
    m.code.insert(0, Step::Get(slot));
    assert!(!snapshots(&m).contains_key(&slot));
    for n in 0..4 {
        let mut m = method.clone();
        let Step::Call(pack) = &mut m.code[write - 2] else {
            unreachable!()
        };
        match n {
            0 => pack.op = Op::Host("vec_new".into()),
            1 => {
                pack.args.pop().unwrap();
            }
            2 => pack.args[0] = Ty::I32,
            _ => m.locals[slot as usize] = Ty::U32,
        }
        assert!(!snapshots(&m).contains_key(&slot));
    }
    roundtrip(p);
}

#[test]
fn a_raw_handle_observer_keeps_private_allocations_through_the_call_chain() {
    let p = program(
        r#"
        use soroban_sdk::{contract,contractimpl,Bytes,Env};
        fn leaf(row:[u32;2], n:u32)->u32{
            let mut acc=0u32;
            #[bounded(20)] for i in 0..n {
                acc=acc.wrapping_add(row[(i % 2) as usize]);
                acc=acc.wrapping_mul(3);
            }
            acc
        }
        fn middle(n:u32)->u32 { leaf([n,4u32],n) }
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn observed(e:Env,n:u32)->(u32,u64){
                let before=Bytes::new(&e).to_val().get_payload();
                let v=middle(n);
                let delta=if n>0 {Bytes::new(&e).to_val().get_payload()-before} else {0u64};
                (v,delta)
            }
            pub fn separate(n:u32)->u32 {
                let row=[n,3u32]; let view=&row[..]; view[0]
            }
        }"#,
    );
    let leaf = p.methods.iter().find(|m| m.name == "leaf").unwrap();
    assert!(Space::plan(&p, leaf).enabled);
    let spaces = plans(&p);
    for name in ["observed", "middle", "leaf"] {
        assert!(!spaces[name].enabled);
    }
    assert!(spaces["separate"].enabled);
    roundtrip(p);
}

#[test]
fn independent_callers_share_their_leaf_body_above_both_root_regions() {
    let p = program(
        r#"
        fn one(pair:[u32;2])->u32{let out=pair.map(|x| x^1);out[1]}
        fn two(pair:[u32;2])->u32{let out=pair.map(|x| x^1);out[1]}
        #[contract]pub fn first(a:u32)->u32{one([a,1])}
        #[contract]pub fn second(a:u32)->u32{let row=[a,2];two(row.map(|x|x^3))}
    "#,
    );
    let spaces = plans(&p);
    assert_eq!(spaces["first"].bytes(), 16);
    assert_eq!(spaces["second"].bytes(), 32);
    for name in ["one", "two"] {
        assert_eq!(spaces[name].offsets[0], (32, 2));
        assert_eq!(spaces[name].bytes(), 48);
    }
    let (_, layout) = encode(&p).unwrap();
    let physical =
        |name: &str| layout.body_for_method[p.methods.iter().position(|m| m.name == name).unwrap()];
    assert_eq!(physical("one"), physical("two"));
    assert_ne!(physical("first"), physical("second"));
    roundtrip(p);
}
