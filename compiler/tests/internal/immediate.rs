//! Exercise the typed rewrite independently of the Wasm, including
//! deliberately invalid intermediate values that should never be folded.
use super::*;
use Step::{Get, Set};

fn val(t: Ty, n: impl ToString) -> Step {
    Expr::literal(t, n).code.pop().unwrap()
}

fn calc(op: &str, a: Ty, b: Ty, ret: Ty) -> Step {
    Step::Call(Call {
        op: Op::Arithmetic(op.into()),
        args: vec![a, b],
        ret,
    })
}

fn run(code: Code) -> Code {
    let mut program = crate::soroban::build(
        "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn inspect(x:u32)->u32 {x}",
    )
    .unwrap();
    let m = &mut program.methods[0];
    m.locals = vec![Ty::U32, Ty::U32, Ty::Bool];
    m.code = code;
    simplify(&mut program);
    program.methods.pop().unwrap().code
}

#[test]
fn constant_operations_obey_signed_width_and_rounding_at_the_limits() {
    use super::super::binary;
    let apply = |op: &str, a: i8, b: i8| binary(op, I256::from(a), I256::from(b), &Ty::I8);
    for (op, a, b, expected) in [
        ("saturating_add", 120, 15, 127),
        ("saturating_sub", -120, 15, -128),
        ("saturating_mul", -120, -2, 127),
        ("/", -7, 3, -2),
        ("%", -7, 3, -1),
        ("rem_euclid", -7, 3, 2),
        ("<<", 65, 1, -126),
        (">>", -7, 1, -4),
    ] {
        assert_eq!(apply(op, a, b).unwrap(), I256::from(expected), "{op}");
    }
    let max = I256::from(u128::MAX);
    assert_eq!(binary("saturating_mul", max, max, &Ty::U128).unwrap(), max);
    for (op, a, b) in [
        ("/", -128, -1),
        ("%", -128, -1),
        ("<<", 1, 8),
        (">>", 1, -1),
        ("+", 127, 1),
    ] {
        assert!(apply(op, a, b).unwrap_err().contains("overflow"), "{op}");
    }
    assert!(apply("/", 1, 0).unwrap_err().contains("division by zero"));
    assert!(apply("other", 1, 0)
        .unwrap_err()
        .contains("unsupported constant operation"));
}

#[test]
fn constant_initializers_require_numeric_literals_and_no_ledger_reads() {
    use super::super::fold;

    let plus_one = |operand| {
        Expr::call(
            Op::Arithmetic("+".into()),
            vec![operand, Expr::literal(Ty::U32, 1)],
            Ty::U32,
        )
    };
    assert_eq!(
        fold(plus_one(Expr::literal(Ty::U32, 6))).unwrap(),
        Expr::literal(Ty::U32, 7)
    );
    // Source literals pass through number() first. Exercise malformed IR
    // directly so a parser failure cannot mask an evaluator regression.
    for operand in [
        Expr::literal(Ty::U32, "bad-number"),
        Expr::call(Op::Host("get_ledger_sequence".into()), vec![], Ty::U32),
    ] {
        assert_eq!(
            fold(plus_one(operand)).unwrap_err(),
            "constants must be literals or closed integer arithmetic"
        );
    }
}

#[test]
fn comparisons_and_rust_widths_require_known_operands() {
    use Ty::{Bool, I16, I32, I8, U32, U8};
    for (op, expected) in [
        ("==", 0),
        ("!=", 1),
        ("<", 1),
        (">", 0),
        ("<=", 1),
        (">=", 0),
    ] {
        let code = vec![val(I16, -2), val(I16, 5), calc(op, I16, I16, Bool)];
        assert_eq!(run(code), [val(Bool, expected)]);
    }
    for (t, x, y, op, n) in [
        (U8, 255, 2, "wrapping_add", 1),
        (U8, 0, 2, "wrapping_sub", 254),
        (I8, -100, 2, "wrapping_mul", 56),
        (I32, -3, 2, "/", -1),
        (I16, -3, 2, "%", -1),
        (U32, 7, 3, "min", 3),
        (U32, 7, 3, "max", 7),
        (I16, -3, 1, "&", 1),
        (I32, -12, 2, "|", -10),
    ] {
        let code = vec![
            val(t.clone(), x),
            val(t.clone(), y),
            calc(op, t.clone(), t.clone(), t.clone()),
        ];
        assert_eq!(run(code), [val(t, n)]);
    }
    let cast = |op| {
        Step::Call(Call {
            op,
            args: vec![I32],
            ret: U8,
        })
    };
    assert_eq!(run(vec![val(I32, -1), cast(Op::IntCast)]), [val(U8, 255)]);
    assert_eq!(run(vec![val(I32, 245), cast(Op::Convert)]), [val(U8, 245)]);
    for code in [
        vec![val(I32, -1), cast(Op::Convert)],
        vec![val(I32, 256), cast(Op::Convert)],
        vec![val(I32, "x"), cast(Op::IntCast)],
        vec![val(U32, 1), cast(Op::IntCast)],
        vec![val(I32, 2147483648u32), cast(Op::IntCast)],
        vec![val(Bool, 0), val(Bool, 2), calc("==", Bool, Bool, Bool)],
        vec![val(I16, 1), val(I16, 1), calc("max", I16, I16, Bool)],
        vec![val(U8, 200), val(U8, 2), calc("*", U8, U8, U8)],
        vec![val(U8, 2), val(U8, 6), calc("unknown", U8, U8, U8)],
        vec![val(U8, 2), val(U32, 1), calc("+", U8, U32, U8)],
        vec![val(U32, 1), val(U32, 0), calc("/", U32, U32, U32)],
        vec![
            val(Ty::U64, 3),
            val(Ty::U64, 3),
            calc("==", Ty::U64, Ty::U64, Bool),
        ],
        vec![Get(0), val(U32, 1), calc("+", U32, U32, U32)],
        vec![
            Step::Call(Call {
                op: Op::Literal("1".to_owned()),
                args: vec![U32],
                ret: I32,
            }),
            cast(Op::IntCast),
        ],
        vec![
            Step::Call(Call {
                op: Op::Host("ledger_sequence".to_owned()),
                args: vec![],
                ret: I32,
            }),
            cast(Op::IntCast),
        ],
    ] {
        assert_eq!(run(code.clone()), code);
    }
}

#[test]
fn facts_do_not_cross_joins_back_edges_or_induction_boundaries() {
    let n = |x: u32| val(Ty::U32, x);
    let add = || calc("+", Ty::U32, Ty::U32, Ty::U32);
    let get = vec![Get(1), n(1), add()];
    let child = vec![n(2), Set(1), Get(1), n(1), add()];
    let collapsed = vec![n(2), Set(1), n(3)];
    for (block, out) in [
        (Step::Block(child.clone()), Step::Block(collapsed.clone())),
        (
            Step::If(child.clone(), get.clone()),
            Step::If(collapsed.clone(), get.clone()),
        ),
        (
            Step::Bounded(vec![Get(2)], child, 4),
            Step::Bounded(vec![Get(2)], collapsed, 4),
        ),
    ] {
        let mut code = vec![block];
        code.extend(get.clone());
        let mut expected = vec![out];
        expected.extend(get.clone());
        assert_eq!(run(code), expected);
    }
    let both = vec![
        n(8),
        Set(1),
        Step::If(vec![n(2), Set(1)], vec![]),
        Get(1),
        n(1),
        add(),
    ];
    assert_eq!(run(both.clone()), both);
    let induction = Step::While(vec![Get(2)], vec![]);
    for barrier in [
        Step::Block(vec![induction.clone()]),
        Step::If(vec![induction], vec![]),
    ] {
        let code = vec![n(2), n(7), add(), barrier];
        assert_eq!(run(code.clone()), code);
    }
}

#[test]
fn rules_are_not_rewritten_and_corrupt_emitted_results_are_rejected() {
    let src = "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn run()->u32 reads {} ensures { result==42 } { 6u32*7u32 }";
    let good = crate::compile(src, true).unwrap();
    assert_eq!(good.wasm, crate::compile_unverified(src).unwrap().wasm);
    let check = good.checks.unwrap();
    check.verify_wasm(&good.wasm, None, None).unwrap();
    let mutated = crate::compile_unverified(&src.replace("7u32", "8u32")).unwrap();
    assert!(check.verify_wasm(&mutated.wasm, None, None).is_err());
    let bad = crate::compile(&src.replace("==42", "==41"), true).unwrap();
    assert_eq!(bad.wasm, good.wasm);
    let err = bad
        .checks
        .unwrap()
        .verify_wasm(&bad.wasm, None, None)
        .unwrap_err();
    assert!(err.to_string().contains("ensures"), "{err}");
}

#[test]
fn only_proved_canonical_words_and_true_asserts_are_identities() {
    let cast = |op, from, ret| {
        Step::Call(Call {
            op,
            args: vec![from],
            ret,
        })
    };
    let check = cast(Op::Check, Ty::U32, Ty::U32);
    let same = cast(Op::Convert, Ty::U32, Ty::U32);
    let assert = cast(Op::Assert, Ty::Bool, Ty::Void);
    let wide = cast(Op::Convert, Ty::U8, Ty::U32);
    let narrow = cast(Op::IntCast, Ty::U32, Ty::U8);
    let repr = cast(Op::Representation, Ty::U8, Ty::U32);
    let entry = vec![Get(0), check.clone(), Set(0)];
    let mut copy = entry.clone();
    copy.extend([Get(0), Set(1), Get(1)]);
    let mut retag = copy.clone();
    retag.push(same.clone());
    // The canonical cast and direct copy both disappear. Validation stays.
    let mut direct = entry.clone();
    direct.push(Get(0));
    assert_eq!(run(retag), direct);
    assert_eq!(run(copy), direct);
    assert_eq!(
        run(vec![Get(0), check.clone(), same.clone()]),
        [Get(0), check.clone()]
    );
    assert_eq!(
        run(vec![Get(0), narrow.clone(), wide]),
        [Get(0), narrow, repr]
    );
    assert_eq!(
        run(vec![val(Ty::Bool, 1), assert.clone()]),
        [val(Ty::Void, 0)]
    );
    assert!(run(vec![val(Ty::Bool, 1), assert.clone(), Step::Drop]).is_empty());
    for unchanged in [
        vec![val(Ty::Bool, 0), assert.clone(), Step::Drop],
        vec![val(Ty::Bool, 0), assert.clone()],
        vec![val(Ty::Bool, 2), assert.clone()],
        vec![Get(2), assert],
        vec![Get(0), same.clone()],
        vec![Get(0), check.clone(), cast(Op::Convert, Ty::U32, Ty::I32)],
        vec![Get(0), check.clone(), cast(Op::IntCast, Ty::U32, Ty::U16)],
        vec![
            Get(0),
            check.clone(),
            Set(0),
            Get(1),
            Set(0),
            Get(0),
            same.clone(),
        ],
        vec![
            Get(2),
            Step::If(vec![Get(0), check, Set(0)], vec![]),
            Get(0),
            same,
        ],
    ] {
        assert_eq!(run(unchanged.clone()), unchanged);
    }
}

#[test]
fn eliminate_only_the_dead_scalar_arm_of_a_known_condition() {
    let yes = val(Ty::Bool, 1);
    let no = val(Ty::Bool, 0);
    let n = |x: u32| val(Ty::U32, x);
    let add = || calc("+", Ty::U32, Ty::U32, Ty::U32);
    let live = vec![n(2), n(3), add()];
    assert_eq!(
        run(vec![yes.clone(), Step::If(live.clone(), vec![n(6)])]),
        [n(5)]
    );
    assert_eq!(
        run(vec![no.clone(), Step::If(vec![n(6)], live.clone())]),
        [n(5)]
    );
    assert_eq!(
        run(vec![
            no.clone(),
            Set(2),
            Get(2),
            Step::If(
                vec![val(Ty::Void, 0)],
                vec![Get(0), Step::Drop, val(Ty::Void, 0)]
            )
        ]),
        [val(Ty::Void, 0)]
    );
    for dead in [
        vec![Step::Invoke("observe".into())],
        vec![n(1), Set(0), n(0)],
        vec![Get(1)],
        vec![Step::Call(Call {
            op: Op::Host("get_ledger_sequence".into()),
            args: vec![],
            ret: Ty::U32,
        })],
    ] {
        let code = vec![yes.clone(), Step::If(vec![n(8)], dead)];
        assert_eq!(run(code.clone()), code);
    }
}

#[test]
fn closed_view_selects_drop_only_the_untaken_path() {
    let vec = Ty::Vec(Box::new(Ty::U32));
    let types = [
        Ty::Array(Box::new(Ty::U32), 2),
        vec.clone(),
        Ty::Bool,
        Ty::U32,
    ];
    let base = Expr::one(types[0].clone(), Get(0)).array_view(vec.clone());
    let middle = Expr::one(vec.clone(), Get(1));
    let host = |op: &str, args| Expr::call(Op::Host(op.into()), args, vec.clone());
    let beyond = host(
        "vec_slice",
        vec![base, Expr::literal(Ty::U32, 0), Expr::literal(Ty::U32, 3)],
    );
    let append = host("vec_append", vec![beyond.clone(), middle.clone()]);
    let nested = vec![Get(2), Step::If(middle.code.clone(), append.code.clone())];
    let rewrite = |flag: Step, left: Code, right: Code| {
        let mut code = vec![flag, Step::If(left, right)];
        Facts {
            types: &types,
            writes: vec![0; 4],
            constants: vec![None; 4],
            canonical: vec![false; 4],
            assigned: vec![],
        }
        .rewrite(&mut code);
        code
    };
    // The out of range endpoint cannot make a dead path trap. The
    // same expression must remain when the selector chooses it.
    assert_eq!(
        rewrite(val(Ty::Bool, 1), middle.code.clone(), nested),
        middle.code
    );
    assert_eq!(
        rewrite(val(Ty::Bool, 0), middle.code.clone(), beyond.code.clone()),
        beyond.code
    );
    assert_eq!(
        rewrite(Get(2), middle.code.clone(), append.code.clone()),
        [Get(2), Step::If(middle.code.clone(), append.code.clone())]
    );
    let mut live = vec![
        val(Ty::U32, 1),
        val(Ty::U32, 0),
        calc("/", Ty::U32, Ty::U32, Ty::U32),
        Step::Drop,
    ];
    live.extend(middle.code.clone());
    assert_eq!(
        rewrite(val(Ty::Bool, 1), live.clone(), append.code.clone()),
        live
    );
    // A write, effect, assertion or response anywhere (even inside
    // a nested conditional) excludes the whole proposed deletion.
    for effect in [
        Step::Invoke("user".into()),
        Step::Response(0),
        Step::Result,
        Step::Return,
        Step::Block(vec![]),
        Set(1),
        Step::Bounded(vec![], vec![], 3),
        Step::Call(Call {
            op: Op::Assert,
            args: vec![Ty::Bool],
            ret: Ty::Void,
        }),
        Step::Call(Call {
            op: Op::Host("require_auth".into()),
            args: vec![Ty::Address],
            ret: Ty::Void,
        }),
        Step::Call(Call {
            op: Op::Storage("K".into(), "get".into()),
            args: vec![],
            ret: vec.clone(),
        }),
    ] {
        let guarded = vec![Get(2), Step::If(vec![Get(1)], vec![effect, Get(1)])];
        assert!(!views::inactive(&types, &guarded));
    }
}

#[test]
fn only_well_typed_independent_sequence_values_are_discardable() {
    let words = Ty::Vec(Box::new(Ty::U32));
    let parts = Ty::Vec(Box::new(words.clone()));
    let types = [
        Ty::BytesN(2),
        Ty::Bytes,
        Ty::U32,
        Ty::Bool,
        words.clone(),
        parts.clone(),
    ];
    let host = |name: &str, args, ret| {
        Step::Call(Call {
            op: Op::Host(name.into()),
            args,
            ret,
        })
    };
    let slice = host(
        "bytes_slice",
        vec![types[0].clone(), Ty::U32, Ty::U32],
        Ty::Bytes,
    );
    let get = host("bytes_get", vec![Ty::Bytes, Ty::U32], Ty::U32);
    let len = host("bytes_len", vec![Ty::Bytes], Ty::U32);
    let append = host("bytes_append", vec![Ty::Bytes, Ty::Bytes], Ty::Bytes);
    let branch = vec![
        Get(0),
        Get(1),
        Get(2),
        get,
        Get(1),
        len,
        slice.clone(),
        Get(1),
        append,
    ];
    assert!(views::inactive(&types, &branch));
    let nested = vec![
        Get(2),
        Get(4),
        host("vec_len", vec![words.clone()], Ty::U32),
        calc("<", Ty::U32, Ty::U32, Ty::Bool),
        Step::If(
            vec![Get(4)],
            vec![Get(5), Get(2), host("vec_get", vec![parts, Ty::U32], words)],
        ),
    ];
    assert!(views::inactive(&types, &nested));
    for bad in [
        vec![],
        vec![Get(2)],
        vec![Get(2), Get(1)],
        vec![Get(6)],
        vec![slice.clone()],
        vec![Get(1), Get(2), Get(2), slice],
        vec![Get(3), Step::If(vec![Get(1)], vec![Get(4)])],
        vec![Get(3), Step::If(vec![Get(1)], vec![])],
        vec![
            Get(4),
            Get(1),
            host(
                "vec_append",
                vec![types[4].clone(), Ty::Bytes],
                types[4].clone(),
            ),
        ],
        vec![
            Get(0),
            Get(2),
            Get(2),
            calc("/", Ty::U32, Ty::U32, Ty::U32),
            Get(2),
            host(
                "bytes_slice",
                vec![types[0].clone(), Ty::U32, Ty::U32],
                Ty::Bytes,
            ),
        ],
    ] {
        assert!(!views::inactive(&types, &bad));
    }
}

#[test]
fn row_construction_can_be_pruned_only_as_an_independent_value() {
    let row = Ty::Array(Box::new(Ty::U32), 2);
    let rows = Ty::Vec(Box::new(row.clone()));
    let types = [Ty::Bool, row.clone(), Ty::U32];
    let host = |name: &str, ret| {
        Step::Call(Call {
            op: Op::Host(name.into()),
            args: vec![],
            ret,
        })
    };
    let pack = |fields, arg| {
        Step::Call(Call {
            op: Op::Pack(fields),
            args: vec![arg],
            ret: rows.clone(),
        })
    };
    let empty = host("vec_new", rows.clone());
    let one = pack(vec![], row.clone());
    let branch = vec![Get(0), Step::If(vec![Get(1), one.clone()], vec![empty])];
    assert!(views::inactive(&types, &branch));
    assert!(views::inactive(&types, &[host("bytes_new", Ty::Bytes)]));
    for bad in [
        vec![host("vec_new", Ty::Bytes)],
        vec![host("bytes_new", rows.clone())],
        vec![one.clone()],
        vec![Get(2), one],
        vec![Get(2), pack(vec![], Ty::U32)],
        vec![Get(1), pack(vec!["x".into()], row)],
    ] {
        assert!(!views::inactive(&types, &bad));
    }
}

#[test]
fn discarded_immediates_and_untaken_none_keep_live_checks_and_non_literals() {
    use Step::{Drop, If};
    let n = |v: u32| val(Ty::U32, v);
    let none = val(Ty::Option(Box::new(Ty::U32)), 0);
    let some = vec![
        Get(0),
        Step::Call(Call {
            op: Op::Representation,
            args: vec![Ty::U32],
            ret: Ty::Option(Box::new(Ty::U32)),
        }),
    ];
    assert_eq!(
        run(vec![val(Ty::Bool, 1), If(some.clone(), vec![none.clone()])]),
        some
    );
    let dynamic = vec![Get(2), If(some, vec![none])];
    assert_eq!(run(dynamic.clone()), dynamic);
    let check = vec![
        Get(0),
        n(0),
        calc("/", Ty::U32, Ty::U32, Ty::U32),
        Drop,
        Get(0),
    ];
    let mut expr = vec![
        n(10),
        Set(1),
        n(10),
        Drop,
        n(2),
        n(3),
        calc("+", Ty::U32, Ty::U32, Ty::U32),
        Drop,
    ];
    expr.extend(check.clone());
    assert_eq!(run(expr), check);
    for step in [
        val(Ty::U8, 256),
        val(Ty::I16, -40000),
        val(Ty::Bool, 2),
        Step::Invoke("produce".into()),
    ] {
        let seq = vec![step, Drop, Get(0)];
        assert_eq!(run(seq.clone()), seq);
    }
}

#[test]
fn a_zero_start_requires_a_normalized_read_and_retains_its_original_check() {
    use Ty::{Bool, U32};
    let check = Step::Call(Call {
        op: Op::Check,
        args: vec![U32],
        ret: U32,
    });
    let le = calc("<=", U32, U32, Bool);
    let keep = vec![Get(0), check.clone(), Set(1)];
    let mut known = keep.clone();
    known.extend([val(U32, 0), Get(1), le.clone()]);
    let mut expected = keep.clone();
    expected.push(val(Bool, 1));
    assert_eq!(run(known), expected);
    // An unchecked argument, an anchored operation with a live operand,
    // and a positive start each still require evaluation.
    for unchanged in [
        vec![val(U32, 0), Get(0), le.clone()],
        vec![val(U32, 0), Get(0), check.clone(), le.clone()],
        [keep, vec![val(U32, 1), Get(1), le]].concat(),
    ] {
        assert_eq!(run(unchanged.clone()), unchanged);
    }
}

#[test]
fn an_inactive_text_view_can_only_project_bytes() {
    let text = Ty::Text(4);
    let view = |from, to| {
        Step::Call(Call {
            op: Op::Representation,
            args: vec![from],
            ret: to,
        })
    };
    let types = [Ty::OwnedText, text.clone()];
    for (i, from) in types.iter().enumerate() {
        let get = Get(i as u32);
        let bytes = Ty::Slice(Box::new(Ty::U8), 4);
        for to in [Ty::Bytes, bytes] {
            assert!(views::inactive(
                &types,
                &[get.clone(), view(from.clone(), to)]
            ));
        }
        assert!(!views::inactive(
            &types,
            &[
                get.clone(),
                view(from.clone(), Ty::Slice(Box::new(Ty::U32), 4))
            ]
        ));
        assert!(!views::inactive(
            &types,
            &[get, view(from.clone(), Ty::String)]
        ));
    }
    assert!(views::inactive(
        &types,
        &[
            Get(0),
            view(Ty::OwnedText, text.clone()),
            view(text, Ty::Bytes)
        ]
    ));
}

#[test]
fn sign_tests_consume_only_a_matching_wide_literal_zero() {
    use Ty::*;
    let test = |step: Step, rhs: &Step| match step {
        Step::Call(c) => sign(&c, Some(rhs)),
        _ => unreachable!(),
    };
    for ty in [I64, I128] {
        for (op, answer) in [
            ("<", Some(false)),
            (">=", Some(true)),
            ("<=", None),
            (">", None),
        ] {
            let cmp = || calc(op, ty.clone(), ty.clone(), Bool);
            assert_eq!(test(cmp(), &val(ty.clone(), 0)), answer);
            assert_eq!(test(cmp(), &val(ty.clone(), 1)), None);
            assert_eq!(test(cmp(), &val(I32, 0)), None);
            assert_eq!(test(cmp(), &Get(0)), None);
            assert_eq!(
                test(cmp(), &calc("-", ty.clone(), ty.clone(), ty.clone())),
                None
            );
        }
    }
    for step in [
        calc("<", U64, U64, Bool),
        calc("<", I64, U64, Bool),
        calc("<", I64, I64, I64),
        calc("<", I32, I32, Bool),
    ] {
        assert_eq!(test(step, &val(I64, 0)), None);
    }
}

#[test]
fn wide_sign_rewrite_keeps_the_left_producer_and_removes_only_literal_zero() {
    for ty in [Ty::I64, Ty::I128] {
        let types = [ty.clone(), ty.clone()];
        let mut facts = Facts {
            types: &types,
            writes: vec![0; 2],
            constants: vec![None; 2],
            canonical: vec![false; 2],
            assigned: vec![],
        };
        for (op, nonnegative) in [("<", false), (">=", true)] {
            let comparison = calc(op, ty.clone(), ty.clone(), Ty::Bool);
            let mut code = vec![Get(0), val(ty.clone(), 0), comparison.clone()];
            facts.rewrite(&mut code);
            let sign = Step::Call(Call {
                op: Op::Bits(BitOp::Sign { nonnegative }),
                args: vec![ty.clone()],
                ret: Ty::Bool,
            });
            assert_eq!(code, [Get(0), sign]);
            for rhs in [Get(1), val(ty.clone(), 1)] {
                let original = vec![Get(0), rhs, comparison.clone()];
                let mut dynamic = original.clone();
                facts.rewrite(&mut dynamic);
                assert_eq!(dynamic, original);
            }
        }
    }
}

#[test]
fn substituted_indices_require_a_stable_value_and_an_in_range_array_read() {
    for (method, n, writes, expected) in [
        ("vec_get", 1, 1, val(Ty::U32, 1)),
        ("vec_get", 2, 1, Get(1)),
        ("vec_get", 1, 2, Get(1)),
        ("vec_remove", 1, 1, Get(1)),
    ] {
        let row = Ty::Array(Box::new(Ty::U32), 2);
        let types = [row.clone(), Ty::U32];
        let mut f = Facts {
            types: &types,
            writes: vec![0, writes],
            constants: vec![None; 2],
            canonical: vec![false; 2],
            assigned: vec![],
        };
        let read = Step::Call(Call {
            op: Op::Host(method.into()),
            args: vec![row.clone(), Ty::U32],
            ret: if method == "vec_get" { Ty::U32 } else { row },
        });
        let mut code = vec![val(Ty::U32, n), Set(1), Get(0), Get(1), read.clone()];
        f.rewrite(&mut code);
        assert_eq!(code, [val(Ty::U32, n), Set(1), Get(0), expected, read]);
    }
}

#[test]
fn stored_single_use_indices_move_only_into_their_exact_access() {
    use Ty::{Bytes, BytesN, U32};
    let number = |n: u32| val(U32, n);
    let op = |name: &str, args, ret| {
        Step::Call(Call {
            op: Op::Host(name.to_owned()),
            args,
            ret,
        })
    };
    let bytes = op("bytes_get", vec![BytesN(3), U32], U32);
    let vec = Ty::Vec(Box::new(U32));
    let word = op("vec_get", vec![vec.clone(), U32], U32);
    let slice = op("bytes_slice", vec![BytesN(3), U32, U32], Bytes);
    let values = op("vec_slice", vec![vec.clone(), U32, U32], vec.clone());
    let apply = |ty: Ty, body: Code| {
        let mut p = crate::soroban::build(
            "#![dialect(Rust)]\n#![soroban]\n#[contract] pub fn inspect(x:u32)->u32 {x}",
        )
        .unwrap();
        let method = &mut p.methods[0];
        method.locals = vec![U32, U32, ty, U32];
        method.code = body;
        simplify(&mut p);
        p.methods.pop().unwrap().code
    };
    for (owner, call) in [(BytesN(3), bytes.clone()), (vec.clone(), word)] {
        let source = vec![number(1), Set(1), Get(2), Get(1), call.clone()];
        let expected = vec![Get(2), number(1), call];
        assert_eq!(apply(owner.clone(), source.clone()), expected);
        assert_eq!(
            apply(owner.clone(), vec![Step::Block(source.clone())]),
            [Step::Block(expected.clone())]
        );
        assert_eq!(
            apply(
                owner,
                vec![Step::Bounded(vec![val(Ty::Bool, 1)], source, 2)]
            ),
            [Step::Bounded(vec![val(Ty::Bool, 1)], expected, 2)]
        );
    }
    for (owner, call) in [(BytesN(3), slice), (vec, values)] {
        let source = vec![
            number(1),
            Set(1),
            number(3),
            Set(3),
            Get(2),
            Get(1),
            Get(3),
            call.clone(),
        ];
        assert_eq!(apply(owner, source), [Get(2), number(1), number(3), call]);
    }
    // Keep both readers, a conditional assignment, a read before
    // assignment, a loop crossing, and any non-access use unchanged.
    let read = vec![Get(2), Get(1), bytes.clone()];
    for source in [
        vec![number(1), Set(1), Get(2), Get(1), bytes.clone(), Get(1)],
        vec![
            number(1),
            Set(1),
            Get(0),
            Step::If(vec![number(2), Set(1)], vec![]),
            Get(2),
            Get(1),
            bytes.clone(),
        ],
        vec![Get(2), Get(1), bytes.clone(), number(1), Set(1)],
        vec![number(1), Set(1), Step::Bounded(vec![Get(0)], read, 2)],
        vec![number(1), Set(1), Get(1), Step::Return],
        vec![number(1), Set(1), Get(1), Get(0), calc("+", U32, U32, U32)],
        vec![
            number(1),
            Set(1),
            Get(2),
            Get(1),
            op("bytes_pop", vec![Bytes], Bytes),
        ],
        vec![number(1), Set(1), Get(2), Get(1), number(0), bytes],
        vec![
            number(1),
            Set(1),
            Get(0),
            Get(1),
            op("vec_get", vec![Ty::Vec(Box::new(Ty::Bool)), U32], U32),
        ],
    ] {
        assert_eq!(apply(BytesN(3), source.clone()), source);
    }
}

#[test]
fn only_dominated_saved_lengths_and_untaken_constant_returns_disappear() {
    let n = |x: u32| val(Ty::U32, x);
    let no = val(Ty::Bool, 0);
    let yes = val(Ty::Bool, 1);
    let arm = Step::If(vec![Get(1)], vec![n(7)]);
    assert_eq!(run(vec![n(5), Set(1), no.clone(), arm.clone()]), [n(7)]);
    assert_eq!(
        run(vec![
            no.clone(),
            Step::If(vec![n(9), Step::Return], vec![n(3)])
        ]),
        [n(3)]
    );
    let changed = vec![n(5), Set(1), n(1), Set(1), no.clone(), arm.clone()];
    assert_eq!(run(changed).last(), Some(&arm));
    let conditional = Step::If(vec![Get(0), Step::Return], vec![n(3)]);
    let unchanged = vec![no, conditional];
    assert_eq!(run(unchanged.clone()), unchanged);
    assert_eq!(
        run(vec![yes, Step::If(vec![Get(0), Step::Return], vec![n(3)])]),
        [Get(0), Step::Return]
    );
}

#[test]
fn only_explicitly_repacked_scalar_results_lose_a_widening_cast() {
    for (from, to) in [
        (Ty::U8, Ty::U32),
        (Ty::U16, Ty::U32),
        (Ty::I16, Ty::I32),
        (Ty::U32, Ty::U32),
    ] {
        for op in [
            "+",
            "-",
            "*",
            "/",
            "%",
            "&",
            "|",
            "^",
            "wrapping_add",
            "wrapping_sub",
            "wrapping_mul",
            "min",
            "max",
        ] {
            let mut code = vec![
                Get(0),
                Get(1),
                calc(op, from.clone(), from.clone(), from.clone()),
            ];
            let cast = |op| {
                Step::Call(Call {
                    op,
                    args: vec![from.clone()],
                    ret: to.clone(),
                })
            };
            let mut expected = code.clone();
            code.push(cast(Op::IntCast));
            if matches!(op, "min" | "max") {
                expected = code.clone();
            } else if from != to {
                expected.push(cast(Op::Representation));
            }
            assert_eq!(run(code), expected, "{op} {from:?}");
        }
    }
}
