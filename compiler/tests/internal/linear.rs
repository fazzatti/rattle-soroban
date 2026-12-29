use super::*;

fn program(body: &str) -> Program {
    crate::soroban::build(&format!(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run(n:u32)->u32 {{ {body} }}"
    ))
    .unwrap()
}

fn planned(p: &Program) -> Space {
    Space::plan(p, &p.methods[0])
}

#[test]
fn sites_have_aligned_non_overlapping_intervals_past_the_pool() {
    let mut p = program("let mut a=[1u32,n,3];let (l,r)=a.split_at_mut(1);l[0]=r[0];r[0]=2;a[0]");
    let mut space = planned(&p);
    assert!(space.enabled);
    space.relocate(88);
    let mut end = 88;
    while !space.offsets.is_empty() {
        let value = space.address() as u64;
        assert_eq!(value as u32, end);
        assert_eq!(end % 8, 0);
        end += ((value >> 32) as u32) * 8;
    }
    assert_eq!(end, 88 + space.bytes() as u32);
    let original = p.methods[0].code.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, original);
}

#[test]
fn private_tags_cannot_flow_to_mixed_host_calls_or_loop_back_edges() {
    for s in [
        "let a=[n,2u32];let p=&a[..1];let mut i=0u32;while i<n{i+=1;}p[0]",
        "let a=[n,3u32];let t=&a[..1];let b=Bytes::new();t[0]+b.len()",
        "let a=[n,3u32];let t=&a[..1];t[0]+env::get_ledger_sequence()",
        "let a=[1u8;8193];let t=&a[..1];t[0] as u32",
    ] {
        assert!(!planned(&program(s)).enabled, "{s}");
    }
    // A method returning an SDK object must use real host handles.
    let p=crate::soroban::build("#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(n:u32)->Vec<u32>{let a=[n,4];let p=&a[..1];Vec::<u32>::new().push_back(p[0])}").unwrap();
    assert!(!planned(&p).enabled);
}

#[test]
fn empty_slices_and_optional_rows_are_distinct_from_void() {
    for code in [
        "let row=[n,7u32];let empty=&row[..0];empty.len() as u32",
        "let row=[n,7u32];let data=&row[..];let v=Some(data.first_chunk::<2>());v.flatten().unwrap()[0]",
        "let row=[n,7u32];let data=&row[..];let r=data.binary_search(&n);r.unwrap_or(4) as u32",
        "let b=[65u8;2];b[n as usize] as u32",
    ]{
        let p=program(code);
        assert!(planned(&p).enabled,"{code}");
        emit(&p).unwrap();
    }
}

#[test]
fn invalid_adapters_do_not_treat_an_address_as_a_host_object() {
    let p = program("n");
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    let mut body = Body {
        imports: &mut pool,
        layout: &mut layout,
        defs: &p.defs,
        code: Adapter::default(),
        next: 1,
        probe: false,
        capture: None,
        shared_limbs: None,
        optional: false,
    };
    for op in [Op::Host("obj_cmp".into()), Op::IntCast] {
        let c = Call {
            op,
            args: vec![Ty::Bytes],
            ret: Ty::U32,
        };
        assert!(body.buffer(&c).unwrap_err().contains("unexpected"));
    }
    let wrong = Call {
        op: Op::Convert,
        args: vec![Ty::Bytes],
        ret: Ty::Bytes,
    };
    assert!(body.buffer(&wrong).unwrap_err().contains("fixed byte"));
}

#[test]
fn private_word_kernels_and_host_loads_are_distinct_on_each_width() {
    for (primitive, word) in [("u8", "n as u8"), ("i16", "n as i16"), ("u32", "n")] {
        let kernel=program(&format!("let input={word};let bytes=input.to_le_bytes();{primitive}::from_le_bytes(bytes) as u32"));
        assert!(planned(&kernel).enabled);
        let bytes = emit(&kernel).unwrap();
        assert_eq!(
            wasmparser::Parser::new(0)
                .parse_all(&bytes)
                .filter_map(|p| match p.unwrap() {
                    wasmparser::Payload::ImportSection(s) => Some(s.count()),
                    _ => None,
                })
                .sum::<u32>(),
            0
        );
    }
}

#[test]
fn private_word_arrays_unpack_once_while_bytes_and_aggregate_inputs_keep_handles() {
    for (ty, rhs, planned) in [
        ("[u32;4]", "a[i as usize]", true),
        ("[u8;4]", "a[i as usize] as u32", false),
        ("[[u32;2];4]", "a[i as usize][0]", false),
        ("[[u32;0];4]", "a[i as usize].len() as u32", false),
        ("([u32;4],u32)", "a.0[i as usize]", false),
    ] {
        let source = format!(
            r#"#![dialect(Rust)]
#![soroban]
fn fold(a:{ty},n:u32)->u32 {{
    let mut value=0u32;
    #[bounded(20)] for i in 0..n {{
        value=value.wrapping_add({rhs});
        value=value.wrapping_add(1);
        value=value.wrapping_mul(3);
    }}
    value
}}
#[contract] pub fn run(n:u32)->u32{{n}}"#
        );
        let mut p = crate::soroban::build(&source).unwrap();
        let f = p.methods.iter().find(|f| f.name == "fold").unwrap();
        let space = Space::plan(&p, f);
        assert_eq!(space.enabled, planned, "{ty}");
        if planned {
            assert_eq!(space.inputs, vec![0]);
            let original = p.methods.clone();
            let bytes = emit(&p).unwrap();
            lift::decode(&mut p, &bytes).unwrap();
            for (method, expected) in p.methods.iter().zip(original) {
                assert_eq!(method.code, expected.code);
            }
        }
    }
}

#[test]
fn a_callee_that_can_use_buffers_cannot_overwrite_its_callers_private_views() {
    for (helpers, enabled) in [
        ("fn fee(n:u32)->u32{if n>3{1}else{2}}", true),
        ("fn fee(n:u32)->u32{let p=[n,3];let b=&p[..];b[0]}", false),
        ("fn one()->u32{1} fn fee(n:u32)->u32{n+one()}", false),
    ] {
        let source = format!(
            r#"#![dialect(Rust)]
#![soroban]
{helpers}
#[contract]pub fn run(n:u32)->u32{{
    let row=[1u32,n];
    let p=&row[..];
    let charge=fee(n);
    p[1].wrapping_sub(charge)
}}"#
        );
        let p = crate::soroban::build(&source).unwrap();
        let f = p.methods.iter().find(|f| f.name == "run").unwrap();
        assert_eq!(Space::plan(&p, f).enabled, enabled, "{helpers}");
    }
}

#[test]
fn word_decoding_in_a_host_method_retains_narrow_integer_loads() {
    for ty in ["u8", "i16", "u32"] {
        let p=program(&format!("let input=n as {ty};let bytes=input.to_le_bytes();let x={ty}::from_le_bytes(bytes);env::get_ledger_sequence().wrapping_add(x as u32)"));
        assert!(!planned(&p).enabled);
        emit(&p).unwrap();
    }
}

#[test]
fn private_push_grows_into_a_fresh_range_and_scalar_blocks_do_not_alias_it() {
    let source = r#"#![dialect(Rust)]
#![soroban]
extern crate alloc;
use alloc::vec::Vec;
fn delta(n:u32)->u32 { if n>1 { return 2; } 1 }
#[contract]pub fn run(n:u32)->u32{
    let mut b=Vec::<u8>::new();
    b.push(4);
    let a=b.as_slice();
    delta(n)+a[0] as u32
}"#;
    let mut p = crate::soroban::build(source).unwrap();
    let fee = p.methods.iter_mut().find(|m| m.name == "delta").unwrap();
    let body = std::mem::take(&mut fee.code);
    fee.code = vec![Step::Block(body)];
    let run = p.methods.iter().find(|m| m.name == "run").unwrap();
    let space = Space::plan(&p, run);
    assert!(space.enabled, "{:?}", run.code);
    assert!(space.bytes() >= 8);
    let code = run.code.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(
        p.methods.iter().find(|m| m.name == "run").unwrap().code,
        code
    );
}

#[test]
fn a_fused_count_and_a_final_sdk_bytes_conversion_round_trip_as_private_operations() {
    let tally = program("let row=[1u32,n,4];row.iter().filter(|&&x|x<n).count() as u32");
    assert!(tally.methods[0].code.iter().any(|s| matches!(
        s,
        Step::Call(Call {
            op: Op::Tally(_),
            ..
        })
    )));
    let bytes = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn render(e:Env,word:u32)->Bytes{
            let data=word.to_be_bytes();
            let view=&data[1..];
            Bytes::from_slice(&e,view)
        }",
    )
    .unwrap();
    assert!(
        planned(&bytes).output.is_some(),
        "{:?}",
        bytes.methods[0].code
    );
    for mut p in [tally, bytes] {
        assert!(planned(&p).enabled);
        let code = p.methods[0].code.clone();
        let module = emit(&p).unwrap();
        lift::decode(&mut p, &module).unwrap();
        assert_eq!(p.methods[0].code, code);
    }
}

#[test]
fn fixed_word_updates_and_byte_results_round_trip_with_their_exact_adapters() {
    let source = "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(e:Env,n:u32)->Bytes{
        let mut row=[1u8,2,3,4]; row[n as usize]=9; Bytes::from_slice(&e,&row)
    }";
    let bytes = crate::soroban::build(source).unwrap();
    let space = planned(&bytes);
    let output = space.output.as_ref().unwrap();
    assert_eq!(output.op, Op::Convert);
    assert_eq!(output.args, [Ty::BytesN(4)]);
    assert!(matches!(space.helper(output), Helper::Buffer(_)));
    let fixed = program("let mut row=[n,4u32];row[n as usize]=7;row[1]");
    assert_eq!(planned(&fixed).bytes(), 4 * 8);
    let search = program("let row=[1u32,3];let s=&row[..];s.binary_search(&n).unwrap_or(4) as u32");
    for mut p in [fixed, search, bytes] {
        assert!(planned(&p).enabled);
        let original = p.methods[0].code.clone();
        let wasm = emit(&p).unwrap();
        lift::decode(&mut p, &wasm).unwrap();
        assert_eq!(p.methods[0].code, original);
    }
}

#[test]
fn sdk_handles_repeated_conversions_and_early_returns_keep_host_outputs() {
    for (params, body) in [
        ("input:Bytes", "input"),
        ("input:BytesN<4>", "let mut row=input.to_array();row[1]=4;Bytes::from_slice(&e,&row)"),
        ("n:u32", "let row=[0u8;4];Bytes::from_slice(&e,&row)"),
        ("n:u32", "let mut row=[0u8;25];row[1]=n as u8;Bytes::from_slice(&e,&row)"),
        ("n:u32", "let mut row=n.to_le_bytes();row[1]=4;let _=Bytes::from_slice(&e,&row);Bytes::from_slice(&e,&row)"),
        ("n:u32", "let mut row=n.to_le_bytes();row[1]=4;if n==7{return Bytes::from_slice(&e,&row[..]);}Bytes::from_slice(&e,&row)"),
    ] {
        let p = crate::soroban::build(&format!(
            "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(e:Env,{params})->Bytes{{{body}}}"
        )).unwrap();
        assert!(!planned(&p).enabled, "{body}");
        emit(&p).unwrap();
    }
    // A plausible final conversion cannot authorize a mismatched view,
    // even if the two casts agree with each other on the wrong width.
    let mut p = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(e:Env,n:u32)->Bytes{
            let mut row=n.to_le_bytes();row[1]=4;Bytes::from_slice(&e,&row)
        }",
    )
    .unwrap();
    assert!(planned(&p).enabled);
    let [.., Step::Call(view), Step::Call(convert)] = p.methods[0].code.as_mut_slice() else {
        panic!("expected a byte view followed by its final conversion");
    };
    view.args[0] = Ty::Array(Box::new(Ty::U8), 3);
    view.ret = Ty::BytesN(3);
    convert.args[0] = Ty::BytesN(3);
    assert!(!planned(&p).enabled);
}

#[test]
fn local_writes_do_not_enable_other_host_calls_aliases_or_unbounded_loops() {
    let mut read = program("let row=[n,4u32];row[1]");
    assert!(planned(&read).enabled);
    let wasm = emit(&read).unwrap();
    let before = read.methods[0].code.clone();
    lift::decode(&mut read, &wasm).unwrap();
    assert_eq!(read.methods[0].code, before);
    for body in [
        "let mut row=[n,4u32];row[0]=n;row[1]+env::get_ledger_sequence()",
        "let mut row=[n,4u32];while row[0]>0{row[0]-=1;}row[1]",
    ] {
        assert!(!planned(&program(body)).enabled, "{body}");
    }
    let mixed = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run(items:Vec<u32>,n:u32)->u32{
            let mut row=[n,4u32];row[1]=items.len();row[0]+row[1]
        }",
    )
    .unwrap();
    assert!(!planned(&mixed).enabled);
    let locals = program("let mut row=[n,4u32];row[1]=n;row[0]");
    let space = planned(&locals);
    assert!(space.enabled);
    for (error, use_buffer) in [(Ty::U32, true), (Ty::DisjointError, true), (Ty::I32, false)] {
        let result = Ty::LocalResult(Box::new(Ty::U32), Box::new(error));
        let call = Call {
            op: Op::Field("0".into()),
            args: vec![result],
            ret: Ty::Bool,
        };
        assert_eq!(matches!(space.helper(&call), Helper::Buffer(_)), use_buffer);
    }
}

#[test]
fn paired_partition_search_and_copy_examples_use_private_views_without_exporting_them() {
    for (source, selected, output) in [
        (
            include_str!("../parity/pivots/contract.rt"),
            &["buckets", "closed"][..],
            &[][..],
        ),
        (
            include_str!("../parity/ranking/contract.rt"),
            &["locate", "trace", "sort", "descending", "tickets", "edit"][..],
            &["sort", "descending", "tickets", "edit"][..],
        ),
        (
            include_str!("../parity/slices/contract.rt"),
            &[
                "adjust", "swap", "edges", "shift", "mark", "rotate", "exchange", "replace",
            ][..],
            &["shift", "mark", "rotate", "exchange", "replace"][..],
        ),
    ] {
        let p = crate::soroban::build(source).unwrap();
        let spaces = Space::plans(&p);
        for name in selected {
            let (f, space) = p
                .methods
                .iter()
                .zip(&spaces)
                .find(|(m, _)| m.name == *name)
                .unwrap();
            assert!(space.enabled, "{name}: {:?}", f.locals);
            assert_eq!(space.output.is_some(), output.contains(name), "{name}");
        }
    }
}

#[test]
fn a_fixed_write_alone_cannot_expand_a_counted_loop_into_many_private_snapshots() {
    use wasmparser::{Operator, Parser, Payload};
    for tail in ["row[0]", "let s=&row[..1];s[0]"] {
        let p = program(&format!(
            "let mut row=[n,4u32]; #[bounded(32)] for i in 0..n {{
                row[0]=row[0].wrapping_add(i);
            }} {tail}"
        ));
        assert_eq!(counters(&p.methods[0].code), 1);
        assert!(planned(&p).enabled);
        let bytes = emit(&p).unwrap();
        let mut has_loop = false;
        for payload in Parser::new(0).parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = payload.unwrap() {
                for op in body.get_operators_reader().unwrap() {
                    has_loop |= matches!(op.unwrap(), Operator::Loop { .. });
                }
            }
        }
        assert!(has_loop);
    }
}

#[test]
fn the_last_guard_and_every_branch_must_fit_the_same_window() {
    let site = Step::Call(Call {
        op: Op::Pack(vec![]),
        args: vec![Ty::U32],
        ret: Ty::Array(Box::new(Ty::U32), 1),
    });
    let test = vec![Step::Block(vec![site.clone()])];
    let body = vec![Step::If(vec![site.clone()], vec![site])];
    let mut space = Space {
        enabled: true,
        ..Space::default()
    };
    // One earlier site, four iterations of three reservations, and one
    // last guard. No ordinary body is allowed at the final test.
    space.offsets = (0..14).map(|i| (i * 8, 1)).collect();
    let ok = space.window(1, &test, &body, 4).unwrap();
    assert_eq!((ok.stride, ok.extra), (24, 10));
    assert!(space.window(1, &test, &body, 1).is_none());
    for i in 4..14 {
        space.offsets[i].1 = 2;
        assert!(space.window(1, &test, &body, 4).is_none());
        space.offsets[i].1 = 1;
    }
    space.offsets[13].0 += 8;
    assert!(space.window(1, &test, &body, 4).is_none());
    let nested = vec![Step::Bounded(vec![], test.clone(), 3)];
    assert!(space.window(1, &test, &nested, 4).is_none());
    let outer = vec![Step::While(test.clone(), vec![])];
    assert!(space.window(1, &outer, &body, 4).is_none());
    space.offsets = vec![(8, 0); 4].into();
    assert!(space.window(0, &test, &vec![], 3).is_none());
}

#[test]
fn nested_writes_expand_the_outer_loop_and_replay_the_last_guard() {
    let mut p = program(
        "let mut row=[n,7u32]; #[bounded(2)] for i in 0..n { #[bounded(2)] for j in 0..n { row[0]=row[1]; } } let s=&row[..1];s[0]",
    );
    let s = planned(&p);
    assert!(s.enabled);
    assert_eq!(s.bytes(), (1 + 2 * 2) * 16);
    let before = &p.methods[0].code;
    let at = before
        .iter()
        .position(|s| matches!(s, Step::Bounded(..)))
        .unwrap_or_else(|| panic!("{before:?}"));
    let Step::Bounded(guard, body, limit) = &before[at] else {
        unreachable!()
    };
    assert_eq!(*limit, 2);
    assert!(s.window(1, guard, body, *limit).is_none());
    let mut expected = before.clone();
    expected.splice(at..=at, unroll(guard, body, *limit));
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, expected);
}

#[test]
fn wire_observers_disable_an_otherwise_eligible_private_array() {
    let mut p = program("let row=[n,2]; let s=&row[..1];s[0]");
    assert!(planned(&p).enabled);
    let legacy = Step::Call(Call {
        op: Op::Wire(Wire::Object),
        args: vec![Ty::U32],
        ret: Ty::Bool,
    });
    p.methods[0]
        .code
        .splice(0..0, [Step::Get(0), legacy, Step::Drop]);
    assert!(!planned(&p).enabled);
}

fn vector_contract(args: &str, ret: &str, body: &str) -> Program {
    crate::soroban::build(&format!(
        r#"#![dialect(Rust)]
#![soroban]
#[contract]pub fn run(e:Env,{args})->{ret}{{{body}}}
"#
    ))
    .unwrap()
}

#[test]
fn vector_exits_preserve_raw_array_slots_and_original_calls_on_lift() {
    for (ret,body,fixed) in [
        ("Vec<u32>","let mut row=[a,b];row.sort_unstable();Vec::from_array(&e,row)",true),
        ("(Vec<u32>,u32)","let mut row=[a,b];let mut calls=0u32;row.sort_unstable_by_key(|x|{calls+=1;*x});(Vec::from_array(&e,row),calls)",true),
        ("(Vec<u32>,u32,u32)","let mut row=[a,b];row[..n as usize].reverse();(Vec::from_array(&e,row),a,n)",false),
        ("(Vec<u32>,u32)","let mut row=[a,b];row[n as usize]=a;(Vec::from_array(&e,row),n)",false),
    ]{
        let mut p=vector_contract("a:u32,b:u32,n:u32",ret,body);
        let space=Space::plans(&p).pop().unwrap();
        assert!(space.enabled,"{body}: {:?}",p.methods[0].code);
        assert_eq!(space.fixed,fixed,"{body}");
        let terminal=space.output.as_ref().unwrap();
        assert!(matches!(space.helper(terminal), Helper::Buffer(_)));
        assert!(!space.reserves(terminal));
        let before=p.methods[0].code.clone();
        let bytes=emit(&p).unwrap();
        lift::decode(&mut p,&bytes).unwrap();
        assert_eq!(p.methods[0].code,before);
    }
}

#[test]
fn only_a_single_fixed_vector_projection_can_finish_a_private_plan() {
    for (args,ret,body) in [
        ("input:Vec<u32>","Vec<u32>","input"),
        ("input:Vec<u32>","Vec<u32>","let mut row=[input.len(),2u32];row.sort_unstable();Vec::from_array(&e,row)"),
        ("a:u32","Vec<u32>","let row=[a,a];Vec::from_array(&e,row)"),
        ("a:u32","Vec<u32>","Vec::from_array(&e,[a,a])"),
        ("a:u32","Vec<u32>","let mut row=[a,a];row.sort_unstable();if a==0{return Vec::from_array(&e,row);}Vec::from_array(&e,row)"),
        ("a:u32","Vec<u32>","let mut row=[a,a];row.sort_unstable();let _=Vec::from_array(&e,row);Vec::from_array(&e,row)"),
        ("a:u32","(Vec<u32>,u32)","let mut row=[a,a];row.sort_unstable();(Vec::from_array(&e,row),a+1)"),
        ("a:u32","(Vec<u32>,Vec<u32>)","let mut row=[a,a];row.sort_unstable();(Vec::from_array(&e,row),Vec::from_array(&e,row))"),
        ("a:u32","(u32,Vec<u32>)","let mut row=[a,a];row.sort_unstable();(a,Vec::from_array(&e,row))"),
        ("a:u32","Vec<u32>","let mut row=[a,a];row.sort_unstable();let v=Vec::from_array(&e,row);v"),
        ("a:u32","Vec<u32>","let mut row=[a,a];row.sort_unstable();let _=e.ledger().sequence();Vec::from_array(&e,row)"),
    ]{
        let p=vector_contract(args,ret,body);
        let space=Space::plans(&p).pop().unwrap();
        assert!(!space.enabled,"{body}");
    }
}

#[test]
fn malformed_vector_views_and_tuple_types_never_materialize_descriptors() {
    let p = vector_contract(
        "a:u32",
        "(Vec<u32>,u32)",
        "let row=[a,a];(Vec::from_array(&e,row),a)",
    );
    let sig = &p.defs.functions["run"];
    let m = &p.methods[0];
    assert!(output::vector(m, sig).is_some());
    let last = m.code.len() - 1;
    let rejects = |i: usize, step: Step| {
        let mut altered = m.clone();
        altered.code[i] = step;
        assert!(output::vector(&altered, sig).is_none());
    };
    rejects(last, Step::Drop);
    rejects(last - 1, Step::Get(u32::MAX));
    rejects(last - 2, Step::Drop);
    rejects(last - 3, Step::Get(u32::MAX));
    let Step::Call(view) = &m.code[last - 2] else {
        panic!("missing vector view")
    };
    for call in [
        Call {
            op: Op::Convert,
            ..view.clone()
        },
        Call {
            ret: Ty::U32,
            ..view.clone()
        },
        Call {
            args: vec![Ty::Array(Box::new(Ty::I32), 2)],
            ..view.clone()
        },
        Call {
            args: vec![Ty::Array(Box::new(Ty::U32), 0)],
            ..view.clone()
        },
        Call {
            args: vec![Ty::Array(Box::new(Ty::U32), 3)],
            ..view.clone()
        },
    ] {
        rejects(last - 2, Step::Call(call));
    }
    let Step::Call(pack) = &m.code[last] else {
        panic!("missing tuple")
    };
    rejects(
        last,
        Step::Call(Call {
            ret: Ty::U32,
            ..pack.clone()
        }),
    );
    rejects(
        last,
        Step::Call(Call {
            args: vec![view.ret.clone(), Ty::I32],
            ..pack.clone()
        }),
    );
    let mut early = p;
    early.methods[0]
        .code
        .splice(0..0, [Step::Get(0), Step::Return]);
    assert!(!Space::plans(&early)[0].enabled);
}

mod conditional_pairs {
    use super::*;
    use wasmparser::{Operator, Parser, Payload};

    const CHOICE: &str = "
        let row=[n,7u32];
        let prefix=&row[..n as usize];
        let (taken,value)=if n==2 {(true,prefix[1])} else {(false,n)};
        if taken {value} else {0}";

    #[test]
    fn ranking_keeps_the_exported_tuple_but_no_host_field_reads() {
        let mut p = crate::soroban::build(include_str!("../parity/ranking/contract.rt")).unwrap();
        let plans = Space::plans(&p);
        let i = p.methods.iter().position(|m| m.name == "locate").unwrap();
        let locate = &p.methods[i];
        let plan = &plans[i];
        assert_eq!(plan.pair, Some(Ty::Tuple(vec![Ty::Bool, Ty::U32])));
        // Both arms get disjoint slots. Neither the failing match default
        // nor the exported four-field return reserves a private pair.
        assert_eq!(plan.bytes(), Space::plan(&p, locate).bytes() + 32);
        let Some(Step::Call(out)) = locate.code.last() else {
            panic!("missing public pack")
        };
        assert!(matches!(plan.helper(out), Helper::Typed(_)));
        let before = locate.code.clone();
        let bytes = emit(&p).unwrap();
        let mut imports = vec![];
        for section in Parser::new(0).parse_all(&bytes) {
            if let Payload::ImportSection(reader) = section.unwrap() {
                for entry in reader {
                    let entry = entry.unwrap();
                    imports.push((entry.module, entry.name));
                }
            }
        }
        assert_eq!(imports, [("v", "g")]);
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[i].code, before);
    }

    #[test]
    fn a_private_pair_read_still_requires_the_canonical_byte_offset() {
        let mut p = program(CHOICE);
        assert!(Space::plans(&p)[0].pair.is_some());
        let mut bytes = emit(&p).unwrap();
        let mut reads = vec![];
        for section in Parser::new(0).parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = section.unwrap() {
                for op in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    let (op, at) = op.unwrap();
                    if matches!(op,Operator::I64Load{memarg} if memarg.offset==8) {
                        reads.push(at);
                    }
                }
            }
        }
        assert_eq!(reads.len(), 1);
        let at = reads[0];
        assert_eq!(&bytes[at..at + 3], [0x29, 3, 8]);
        bytes[at + 2] = 0;
        assert!(lift::decode(&mut p, &bytes).is_err());
    }

    #[test]
    fn a_nested_choice_preserves_its_prefix_and_only_an_unconditional_trap_can_omit_a_pair() {
        let mut p = program(&CHOICE.replace(
            "else {(false,n)}",
            "else if n==1 {(true,prefix[0])} else {(false,n)}",
        ));
        let field_types = Ty::Tuple(vec![Ty::Bool, Ty::U32]);
        let mut code = p.methods[0].code.clone();
        assert_eq!(Space::plans(&p)[0].pair.as_ref(), Some(&field_types));
        let bytes = emit(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, code);

        // In the lowering for an exhaustive match the terminal default
        // arm has the pair's result type, but always traps. Replacing
        // false with true or mixing up result types breaks that invariant.
        let m = &mut p.methods[0];
        let sig = &p.defs.functions[&m.name];
        let at = code.windows(2).position(|w| matches!(w, [Step::If(..), Step::Set(i)] if m.locals[*i as usize] == field_types)).unwrap();
        for (flag, ty, accepted) in [
            (0, field_types.clone(), true),
            (1, field_types.clone(), false),
            (0, Ty::U32, false),
        ] {
            let Step::If(_, no) = &mut code[at] else {
                unreachable!()
            };
            let Some(Step::If(_, fallback)) = no.last_mut() else {
                panic!("nested conditional missing")
            };
            *fallback = Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, flag)], ty).code;
            m.code.clone_from(&code);
            assert_eq!(tuples::candidate(sig, m).is_some(), accepted);
        }
    }

    #[test]
    fn reject_pair_escapes_aliases_and_nonconstructing_match_arms() {
        let p = program(CHOICE);
        let m = &p.methods[0];
        let sig = &p.defs.functions[&m.name];
        let pair = tuples::candidate(sig, m).unwrap();
        let at = m
            .code
            .iter()
            .position(|s| matches!(s,Step::Set(i) if m.locals[*i as usize]==pair))
            .unwrap();
        let Step::Set(slot) = m.code[at] else {
            unreachable!()
        };
        let rejects = |m: &Method| assert!(tuples::candidate(sig, m).is_none(), "{:?}", m.code);
        for step in [
            Step::Get(slot),
            Step::Set(slot),
            Step::Bounded(vec![], vec![Step::Get(slot)], 2),
            Step::If(vec![Step::Get(slot)], vec![]),
            Step::Invoke("callback".into()),
            Step::Return,
            Step::Call(Call {
                op: Op::Wrap,
                args: vec![pair.clone()],
                ret: Ty::Option(Box::new(pair.clone())),
            }),
        ] {
            let mut escaped = m.clone();
            escaped.code.push(step);
            rejects(&escaped);
        }
        let mut wrong = m.clone();
        wrong.code[at + 2] = wrong.code[at + 5].clone();
        rejects(&wrong);
        wrong.code.remove(at + 1);
        rejects(&wrong);
        let mut nested = m.clone();
        nested.locals[slot as usize] = Ty::Tuple(vec![Ty::U32, pair.clone()]);
        rejects(&nested);
        for other in [
            vec![Step::Get(slot)],
            Expr::call(Op::Assert, vec![Expr::literal(Ty::Bool, 1)], pair.clone()).code,
            Expr::call(
                Op::Pack(vec![]),
                vec![Expr::literal(Ty::Bool, 1)],
                pair.clone(),
            )
            .code,
        ] {
            let mut wrong = m.clone();
            let Step::If(_, no) = &mut wrong.code[at - 1] else {
                unreachable!()
            };
            *no = other;
            rejects(&wrong);
        }
        let mut public = sig.clone();
        public.ret = pair.clone();
        assert!(tuples::candidate(&public, m).is_none());
        let mut incoming = sig.clone();
        incoming.args[0].1 = pair;
        assert!(tuples::candidate(&incoming, m).is_none());
    }

    #[test]
    fn an_incoming_private_call_or_exhausted_arena_retains_the_original_plan() {
        let mut p = program(CHOICE);
        let root = p.methods[0].name.clone();
        let mut caller = p.methods[0].clone();
        caller.name = "caller".into();
        caller.code = vec![Step::Get(0), Step::Invoke(root.clone())];
        let mut sig = p.defs.functions[&root].clone();
        sig.public = false;
        p.defs.functions.insert(caller.name.clone(), sig);
        p.methods.push(caller);
        assert!(Space::plans(&p).iter().all(|s| s.pair.is_none()));

        let mut full = program(CHOICE);
        let count = (65536 - planned(&full).bytes()) / 8;
        let mut prior = vec![Step::Get(0); count];
        prior.push(Step::Call(Call {
            op: Op::Pack(vec![]),
            args: vec![Ty::U32; count],
            ret: Ty::Vec(Box::new(Ty::U32)),
        }));
        prior.push(Step::Drop);
        full.methods[0].code.splice(0..0, prior);
        let space = &Space::plans(&full)[0];
        assert!(space.enabled && space.pair.is_none());
        assert_eq!(space.bytes(), 65536);
    }
}

#[test]
fn writeback_reserves_a_different_address_for_each_live_append() {
    let mut p = program("let mut row=[n,2u32,3,4]; row.copy_within(1..3,n as usize);row[0]^row[3]");
    let s = &Space::plans(&p)[0];
    assert!(s.enabled && !s.fixed);
    // The original, the joined prefix and the optional trailing join.
    // A four-word view cannot have a longer joined prefix than its owner.
    assert_eq!(
        s.offsets.iter().copied().collect::<Vec<_>>(),
        [(0, 4), (32, 8), (96, 8)]
    );
    assert_eq!(s.bytes(), 160);
    let before = p.methods[0].code.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, before);
}

#[test]
fn growing_windows_keep_branch_maxima_and_an_independent_final_test() {
    let edit = Step::Call(Call {
        op: Op::Host("vec_push_back".into()),
        args: vec![Ty::Vec(Box::new(Ty::U32)), Ty::U32],
        ret: Ty::Vec(Box::new(Ty::U32)),
    });
    let test = vec![edit.clone()];
    let body = vec![Step::If(vec![edit.clone()], vec![edit])];
    let mut s = Space {
        enabled: true,
        ..Space::default()
    };
    for width in [2, 1, 2, 3, 2, 4, 1, 5] {
        s.offsets.push_back((s.bytes, width));
        s.bytes += width * 8;
    }
    let raw = s.offsets.clone();
    let nested = vec![Step::Bounded(vec![], test.clone(), 2)];
    s.pad_growth(1, &nested, &body);
    s.pad_growth(1, &test, &nested);
    s.pad_growth(1, &vec![], &vec![]);
    assert_eq!(s.offsets, raw);
    assert!(s.window(1, &test, &body, 2).is_none());
    s.pad_growth(1, &test, &body);
    assert_eq!(
        s.offsets,
        [
            (0, 2),
            (16, 5),
            (56, 4),
            (88, 3),
            (112, 5),
            (152, 4),
            (184, 3),
            (208, 5)
        ]
    );
    assert_eq!(s.bytes, 248);
    let layout = s.window(1, &test, &body, 2).unwrap();
    assert_eq!((layout.stride, layout.extra), (96, 4));

    // A packed layout can fit exactly even if padding the first
    // iteration by one additional element would exceed one page.
    s.offsets = VecDeque::from([(0, 8189), (65512, 1), (65520, 2)]);
    s.bytes = 65536;
    let raw = s.offsets.clone();
    s.pad_growth(1, &vec![], &test);
    assert_eq!(s.offsets, raw);
    assert_eq!(s.bytes, 65536);
}

#[test]
fn bounded_pushes_share_instructions_and_preserve_distinct_logical_lengths() {
    let mut p = program(
        "let mut ids=alloc::vec![n]; #[bounded(3)] for i in 0..n { ids.push(i); }
        ids[ids.len()-1].wrapping_add(ids.len() as u32)",
    );
    let s = planned(&p);
    assert!(s.enabled, "{:?}", p.methods[0].code);
    let regular: Vec<_> = s.offsets.iter().rev().take(3).copied().collect();
    assert_eq!(regular, [(72, 4), (40, 4), (8, 4)]);
    let before = p.methods[0].code.clone();
    let bytes = emit(&p).unwrap();
    lift::decode(&mut p, &bytes).unwrap();
    assert_eq!(p.methods[0].code, before);

    let engine = wasmi::Engine::default();
    let module = wasmi::Module::new(&engine, &bytes[..]).unwrap();
    let mut store = wasmi::Store::new(&engine, ());
    let instance = wasmi::Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    let run = instance.get_typed_func::<i64, i64>(&store, "run").unwrap();
    let tag = |n: i64| n << 32 | 4;
    for (n, result) in [(0, 1), (1, 2), (2, 4), (3, 6)] {
        assert_eq!(run.call(&mut store, tag(n)).unwrap(), tag(result));
    }
    assert!(run.call(&mut store, tag(4)).is_err());
}

#[test]
fn growable_descriptors_stay_private_and_require_a_single_word_element() {
    for body in [
        "let mut a=alloc::vec![n]; a.push(3); a[0]+env::get_ledger_sequence()",
        "let mut a=alloc::vec![n as u64]; a.push(3u64); a[0] as u32",
        "let mut a=alloc::vec![[n,2]]; a.push([3,4]); a[1][0]",
        "let a=alloc::vec![[n;0]]; a.len() as u32",
        "let mut a=alloc::vec![n]; while a.len()<5 { a.push(3); } a[0]",
    ] {
        assert!(!planned(&program(body)).enabled, "{body}");
    }
    for body in [
        "let mut a=alloc::vec![n]; a.insert(0,3); a.remove(1)",
        "let mut a=alloc::vec![n as u8]; a.insert(0,3); a.remove(1) as u32",
        "let mut a=alloc::collections::VecDeque::from([n,3]); a.push_front(2); a.pop_back().unwrap()",
        "let mut a=alloc::collections::LinkedList::from([n,3]); a.push_front(2); a.pop_back().unwrap()",
        "let a=alloc::collections::BinaryHeap::from([n]); *a.peek().unwrap()",
    ] {
        let mut p = program(body);
        assert!(planned(&p).enabled, "{body} {:?}",p.methods[0].code);
        let before = p.methods[0].code.clone();
        let bytes = emit(&p).unwrap();
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, before);
    }
}

#[test]
fn parsing_a_saved_field_and_selecting_its_error_are_private_operations() {
    for body in [
        "let text=\"+32\"; u8::from_str_radix(text,n).unwrap_or(0) as u32",
        "let text=\"true\"; if text.parse::<bool>().is_ok() {n} else {0u32}",
        "let text=\"a\"; if text.parse::<char>().is_ok() {n} else {0u32}",
        "let text=\"256\"; match text.parse::<u8>() {
          Ok(v)=>v as u32, Err(e)=>match e.kind() {
            IntErrorKind::PosOverflow=>n, _=>0u32
          }
        }",
    ] {
        let mut p = program(body);
        crate::soroban::frontend::constants::simplify(&mut p);
        assert!(planned(&p).enabled, "{body}");
        let (bytes, layout) = encode(&p).unwrap();
        assert_eq!(layout.imports, 0, "{body}");
        let saved = p.methods[0].code.clone();
        lift::decode(&mut p, &bytes).unwrap();
        assert_eq!(p.methods[0].code, saved);
    }
}

#[test]
fn local_ordering_carries_one_scalar_winner_and_only_the_required_tests() {
    fn count(code: &[Step], matches: fn(&Call) -> bool) -> usize {
        code.iter()
            .map(|step| match step {
                Step::Call(c) => usize::from(matches(c)),
                Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                    count(a, matches) + count(b, matches)
                }
                Step::Block(body) => count(body, matches),
                _ => 0,
            })
            .sum()
    }
    let reads = |c: &Call| matches!(&c.op, Op::Host(name) if name=="vec_get");
    let ordering = |c: &Call| c.args == [Ty::Ordering, Ty::Ordering];
    let scalar =
        program("let mut row=[n,4u32,7]; *row.select_nth_unstable_by(n as usize,|x,y| y.cmp(x)).1");
    let code = &scalar.methods[0].code;
    // Three challengers including the initial winner, one old endpoint,
    // three interior-sort inputs and the caller's pivot projection.
    assert_eq!(count(code, reads), 4 + 3 + 1);
    assert_eq!(count(code, ordering), 0);

    let pair = program("let mut row=[n,4u32]; *row.select_nth_unstable(n as usize).1");
    assert_eq!(count(&pair.methods[0].code, reads), 3 + 1);

    // Wide integers can carry object handles. Both the original reads
    // and the three-way callback result must survive on this path.
    let wide = program(
        "let mut row=[n as i64,4i64,7]; (*row.select_nth_unstable_by(n as usize,|x,y| y.cmp(x)).1) as u32",
    );
    let code = &wide.methods[0].code;
    assert_eq!(count(code, reads), 6 + 3 + 1);
    assert!(count(code, ordering) > 0);

    let search = program("let row=[1u32,3,3,3,6,9]; row.binary_search(&n).unwrap_or(6) as u32");
    let code = &search.methods[0].code;
    assert_eq!(
        count(code, |c| c.args == [Ty::Ordering, Ty::Ordering]
            && c.op == Op::Arithmetic("<=".into())),
        0
    );
    assert!(
        count(code, ordering) > 0,
        "the final tie check is still required"
    );

    for operation in ["reverse", "sort_unstable"] {
        let view = program(&format!(
            "let mut row=[1u32,3,2,4]; let part=&mut row[..n as usize]; part.{operation}(); row[0]"
        ));
        let code = &view.methods[0].code;
        assert_eq!(
            count(code, |c| matches!(&c.op, Op::Host(name) if name=="vec_len")),
            1,
            "{operation}"
        );
    }
}
