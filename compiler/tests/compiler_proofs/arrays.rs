//! Check direct array reads against their value semantics. On the host path
//! observe the packed memory, then every index, handle, write and trap.
use super::*;
use wasm::{Event, Reply};
use z3::ast::Ast;

#[path = "vector_extend.rs"]
mod vector_extend;

fn tagged(v: &BV) -> Bool {
    v.extract(31, 0).eq(u32v(4))
}
fn pack(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}
fn handle(name: &str) -> BV {
    BV::new_const(name, 32).concat(u32v(75))
}

fn differs(e: &Event, enabled: &Bool, args: &[BV]) -> Bool {
    assert_eq!(e.args.len(), args.len());
    let wrong = Bool::or(
        &e.args
            .iter()
            .zip(args)
            .map(|(a, b)| a.ne(b))
            .collect::<Vec<_>>(),
    );
    Bool::or(&[
        enabled.xor(&e.enabled),
        Bool::and(&[enabled.clone(), wrong]),
    ])
}

fn packed(e: &Event, valid: &Bool, a: &BV, b: &BV) -> Bool {
    let contents = Bool::or(&[e.word_at(0).ne(a), e.word_at(8).ne(b)]);
    Bool::or(&[
        differs(e, valid, &[pack(0), pack(2)]),
        Bool::and(&[valid.clone(), contents]),
    ])
}

// A private function taking only scalar arguments cannot use its caller's
// scratch space. This keeps the original two-call host path observable.
fn via_helper(result: &str, expr: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
#![soroban]
fn read(a:u32,b:u32,i:u32)->{result} {{ {expr} }}
#[contract] pub fn run(a:u32,b:u32,i:u32)->{result} reads {{}} {{ read(a,b,i) }}"#
    ))
}

fn local_obligation(bytes: &[u8], fallible: bool) -> Bool {
    let [a, b, i] = ["a", "b", "i"].map(|n| BV::new_const(n, 64));
    let valid = Bool::and(&[tagged(&a), tagged(&b), tagged(&i)]);
    let index = i.extract(63, 32);
    let inside = index.bvult(u32v(2));
    let item = index.eq(u32v(0)).ite(&a, &b);
    let expected = Outcome {
        word: inside.ite(&item, &word(2)),
        trap: if fallible {
            valid.not()
        } else {
            Bool::and(&[valid, inside]).not()
        },
    };
    inequivalence(Module::parse(bytes).run("run", &[a, b, i]), expected)
}

fn read_obligation(bytes: &[u8], fallible: bool) -> Bool {
    let [a, b, i] = ["a", "b", "i"].map(|n| BV::new_const(n, 64));
    let valid = Bool::and(&[tagged(&a), tagged(&b), tagged(&i)]);
    let row = handle("row");
    let create = Bool::new_const("creation fails");
    let lookup = Bool::new_const("lookup fails");
    let created = Bool::and(&[valid.clone(), create.not()]);
    let offset = i.extract(63, 32);
    let inside = offset.bvult(u32v(2));
    let read = Bool::and(&[created.clone(), inside.clone()]);
    let item = offset.eq(u32v(0)).ite(&a, &b);
    let module = Module::with_imports(bytes, &[("v", "1", 2), ("v", "g", 2)]);
    let (actual, events) = module.scripted(
        "run",
        &[a.clone(), b.clone(), i.clone()],
        &[
            Reply {
                import: 1,
                word: row.clone(),
                trap: create,
            },
            Reply {
                import: 0,
                word: item.clone(),
                trap: lookup.clone(),
            },
        ],
    );
    let expected = Outcome {
        word: inside.ite(&item, &word(2)),
        trap: Bool::or(&[
            created.not(),
            if fallible {
                Bool::from_bool(false)
            } else {
                inside.not()
            },
            Bool::and(&[read.clone(), lookup]),
        ]),
    };
    Bool::or(&[
        inequivalence(actual, expected),
        packed(&events[0], &valid, &a, &b),
        differs(&events[1], &read, &[row, i]),
    ])
}

#[test]
fn fixed_array_lookup_either_traps_or_returns_none_at_the_boundary() {
    for (expr, result, fallible) in [
        ("[a,b][i as usize]", "u32", false),
        ("[a,b].get(i as usize).copied()", "Option<u32>", true),
    ] {
        let bytes = compile("a:u32,b:u32,i:u32", result, expr);
        unsat(expr, local_obligation(&bytes, fallible));
        let host = via_helper(result, expr);
        unsat(expr, read_obligation(&host, fallible));
    }
}

#[test]
fn compound_assignment_checks_both_access_and_sum_before_writing() {
    let body = "let mut row=[a,b];row[i as usize]+=v;row[0]";
    let local = compile("a:u32,b:u32,i:u32,v:u32", "u32", body);
    // A private helper taking only scalars does not borrow its caller's
    // private buffer space. Prove the original four-event host script for
    // that boundary and the import-free public path with the same inputs.
    let bytes = artifact(&format!(
        r#"#![dialect(Rust)]
#![soroban]
fn adjust(a:u32,b:u32,i:u32,v:u32)->u32 {{ {body} }}
#[contract] pub fn run(a:u32,b:u32,i:u32,v:u32)->u32 reads {{}} {{ adjust(a,b,i,v) }}"#
    ));
    let module = Module::with_imports(&bytes, &[("v", "1", 2), ("v", "0", 3), ("v", "g", 2)]);
    let [a, b, i, v] = ["a", "b", "i", "v"].map(|n| BV::new_const(n, 64));
    let valid = Bool::and(&[tagged(&a), tagged(&b), tagged(&i), tagged(&v)]);
    let old = handle("old");
    let new = handle("new");
    let [create, load, store, last] = ["create", "load", "store", "last"].map(Bool::new_const);
    let low = i.extract(63, 32);
    let selected = low.eq(u32v(0)).ite(&a, &b);
    let operand = selected.extract(63, 32);
    let sum = operand.zero_ext(1).bvadd(v.extract(63, 32).zero_ext(1));
    let fits = sum.extract(32, 32).eq(BV::from_u64(0, 1));
    let written = sum.extract(31, 0).concat(u32v(4));
    let answer = low.eq(u32v(0)).ite(&written, &a);
    prove(
        "local array update with checked index and sum",
        &local,
        &[a.clone(), b.clone(), i.clone(), v.clone()],
        Outcome {
            word: answer.clone(),
            trap: Bool::or(&[valid.not(), low.bvuge(u32v(2)), fits.not()]),
        },
    );
    let read = Bool::and(&[valid.clone(), create.not(), low.bvult(u32v(2))]);
    let write = Bool::and(&[read.clone(), load.not(), fits]);
    let reread = Bool::and(&[write.clone(), store.not()]);
    let returned = Bool::and(&[reread.clone(), last.not()]);
    let (actual, events) = module.scripted(
        "run",
        &[a.clone(), b.clone(), i.clone(), v],
        &[
            Reply {
                import: 2,
                word: old.clone(),
                trap: create,
            },
            Reply {
                import: 0,
                word: selected,
                trap: load,
            },
            Reply {
                import: 1,
                word: new.clone(),
                trap: store,
            },
            Reply {
                import: 0,
                word: answer.clone(),
                trap: last,
            },
        ],
    );
    unsat(
        "array update with checked sum",
        Bool::or(&[
            inequivalence(
                actual,
                Outcome {
                    word: answer,
                    trap: returned.not(),
                },
            ),
            packed(&events[0], &valid, &a, &b),
            differs(&events[1], &read, &[old.clone(), i.clone()]),
            differs(&events[2], &write, &[old, i, written]),
            differs(&events[3], &reread, &[new, pack(0)]),
        ]),
    );
}

#[test]
fn overlapping_array_stores_must_have_a_counterexample() {
    let mut bytes = via_helper("u32", "[a,b][i as usize]");
    // i32.const 8, local.get 1, i64.store. Move the second word to 0.
    let marker = [0x41, 8, 0x20, 1, 0x37];
    let sites = bytes
        .windows(marker.len())
        .enumerate()
        .filter_map(|(i, m)| (m == marker).then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(sites.len(), 1);
    bytes[sites[0] + 1] = 0;
    let solver = solver_for(read_obligation(&bytes, false));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn overlapping_private_array_stores_must_have_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = compile("a:u32,b:u32,i:u32", "u32", "[a,b][i as usize]");
    let mut sites = Vec::new();
    for item in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = item.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Operator::I64Store { memarg }, at) = op.unwrap() {
                    if memarg.offset == 8 {
                        sites.push(at);
                    }
                }
            }
        }
    }
    // i64.store, alignment, offset. Redirect the second word to slot zero.
    assert_eq!(sites.len(), 1);
    let offset = sites[0] + 2;
    assert_eq!(bytes[offset], 8);
    bytes[offset] = 0;
    assert_eq!(
        solver_for(local_obligation(&bytes, false)).check(),
        SatResult::Sat
    );
}

fn multiplicity(data: &[BV], x: &BV) -> BV {
    data.iter().fold(u32v(0), |n, y| n.bvadd(flag(x.eq(y), 32)))
}

// Check the order and the number of occurrences of each input word in
// the array presented to the host. No reference sorting algorithm is used.
fn sort_obligation(bytes: &[u8], n: u32, descending: bool, private: bool) -> Bool {
    let imports = [("v", "1", 2), ("v", "g", 2)];
    let m = Module::with_imports(bytes, &imports[usize::from(private)..]);
    let inputs = (0..n)
        .map(|i| BV::new_const(format!("item {i}"), 64))
        .collect::<Vec<_>>();
    let tag = u32v(if descending { 5 } else { 4 });
    let valid = Bool::and(
        &inputs
            .iter()
            .map(|v| v.extract(31, 0).eq(&tag))
            .collect::<Vec<_>>(),
    );
    let original = handle("original");
    let returned = handle("returned");
    let mut replies = Vec::new();
    if !private {
        replies.push(Reply {
            import: 1,
            word: original.clone(),
            trap: Bool::new_const("create failed"),
        });
        replies.extend(inputs.iter().enumerate().map(|(i, v)| Reply {
            import: 0,
            word: v.clone(),
            trap: Bool::new_const(format!("read {i} failed")),
        }));
    }
    replies.push(Reply {
        import: usize::from(!private),
        word: returned.clone(),
        trap: Bool::new_const("pack failed"),
    });
    let (actual, events) = m.scripted("run", &inputs, &replies);
    let mut wrong = vec![];
    let mut live = valid.clone();
    if !private {
        wrong.push(differs(&events[0], &valid, &[pack(0), pack(n)]));
        live = Bool::and(&[live, replies[0].trap.not()]);
        for (i, x) in inputs.iter().enumerate() {
            wrong.push(Bool::and(&[
                valid.clone(),
                events[0].word_at(8 * i as u64).ne(x),
            ]));
            wrong.push(differs(
                &events[1 + i],
                &live,
                &[original.clone(), pack(i as u32)],
            ));
            live = Bool::and(&[live, replies[1 + i].trap.not()]);
        }
    }
    let packed = events.last().unwrap();
    // A private array can move as long as the entire range is aligned,
    // in bounds and the exact range sent to the SDK contains the result.
    let start = packed.args[0].simplify().as_u64().unwrap() >> 32;
    assert_eq!(start % 8, 0);
    assert!(start + 8 * u64::from(n) <= 65536);
    if !private {
        assert_eq!(start, 0);
    }
    wrong.push(differs(packed, &live, &[pack(start as u32), pack(n)]));
    let data = (0..n)
        .map(|i| packed.word_at(start + 8 * u64::from(i)))
        .collect::<Vec<_>>();
    for pair in data.windows(2) {
        let fail = if descending {
            pair[0].bvslt(&pair[1])
        } else {
            pair[0].bvugt(&pair[1])
        };
        wrong.push(Bool::and(&[live.clone(), fail]));
    }
    let any_word = BV::new_const("word whose multiplicity changes", 64);
    let changed = multiplicity(&inputs, &any_word).ne(multiplicity(&data, &any_word));
    wrong.push(Bool::and(&[live.clone(), changed]));
    wrong.push(inequivalence(
        actual,
        Outcome {
            word: returned,
            trap: Bool::or(&[live.not(), replies.last().unwrap().trap.clone()]),
        },
    ));
    Bool::or(&wrong)
}

fn sorted_program(descending: bool, private: bool) -> Vec<u8> {
    let (params, args, ret, body) = if descending {
        (
            "e:Env,a:i32,b:i32,c:i32",
            "e,a,b,c",
            "Vec<i32>",
            "let mut row=[a,b,c];row.sort_unstable_by(|x,y|y.cmp(x));Vec::from_array(&e,row)",
        )
    } else {
        (
            "e:Env,a:u32,b:u32,c:u32,d:u32,f:u32",
            "e,a,b,c,d,f",
            "Vec<u32>",
            "let mut row=[a,b,c,d,f];row.sort_unstable();Vec::from_array(&e,row)",
        )
    };
    if private {
        return compile(params, ret, body);
    }
    // An internal function returning an SDK vector forces the original
    // host path. Check its intermediate object and every lookup as well.
    artifact(&format!(
        r#"#![dialect(Rust)]
#![soroban]
fn ordered({params}) -> {ret} {{ {body} }}
#[contract]
pub struct Kernel;
#[contractimpl]
impl Kernel {{
    pub fn run({params}) -> {ret} reads {{}} {{ ordered({args}) }}
}}"#
    ))
}

#[test]
fn sorting_preserves_multiplicities_even_for_repeated_inputs() {
    for private in [false, true] {
        for (descending, n) in [(false, 5), (true, 3)] {
            let bytes = sorted_program(descending, private);
            let obligation = sort_obligation(&bytes, n, descending, private);
            require_unsat(
                &format!("{n} items, descending={descending}, private array={private}"),
                memory_solver_for(obligation),
            );
        }
    }
}

#[test]
fn signed_unsigned_sort_mixup_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    for private in [false, true] {
        let mut bytes = sorted_program(false, private);
        let mut sites = vec![];
        for entry in Parser::new(0).parse_all(&bytes) {
            if let Payload::CodeSectionEntry(body) = entry.unwrap() {
                for op in body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                {
                    if let (Operator::I64LtU, i) = op.unwrap() {
                        sites.push(i);
                    }
                }
            }
        }
        // The ten comparisons are inlined. Each one alone can change
        // the result, even when all other comparisons stay unsigned.
        assert_eq!(sites.len(), 10);
        for pos in sites {
            assert_eq!(bytes[pos], 0x54);
            bytes[pos] = 0x53; // i64.lt_s
            assert_eq!(
                memory_solver_for(sort_obligation(&bytes, 5, false, private)).check(),
                SatResult::Sat,
                "comparison at {pos}"
            );
            bytes[pos] = 0x54;
        }
    }
}

#[test]
fn binary_partition_returns_the_linear_count_with_duplicate_keys() {
    for inclusive in [false, true] {
        let relation = if inclusive { "<=" } else { "<" };
        let body = format!("let a=[1u32,3,3,7]; a.partition_point(|v| *v {relation} k) as u32");
        let local = compile("k:u32", "u32", &body);
        // A private scalar helper has no array-argument convention.
        // Keep the ordered host probes and their separate failure flags
        // as a second check alongside the closed public array.
        let bytes = artifact(&format!(
            r#"#![dialect(Rust)]
#![soroban]
fn search(k:u32)->u32 {{ {body} }}
#[contract] pub fn run(k:u32)->u32 reads {{}} {{ search(k) }}"#
        ));
        let module = Module::with_imports(&bytes, &[("v", "1", 2), ("v", "g", 2)]);
        let key = BV::new_const("key", 64);
        let table = handle("table");
        let data = [1, 3, 3, 7].map(pack);
        let test = |v: &BV| {
            if inclusive {
                v.bvule(&key)
            } else {
                v.bvult(&key)
            }
        };
        let index = data.iter().fold(u32v(0), |n, v| n.bvadd(flag(test(v), 32)));
        prove(
            &format!("local partition_point {relation}"),
            &local,
            std::slice::from_ref(&key),
            Outcome {
                word: index.concat(u32v(4)),
                trap: tagged(&key).not(),
            },
        );
        let pick = |pos: &BV| {
            (0..3).rev().fold(data[3].clone(), |acc, i| {
                pos.eq(pack(i)).ite(&data[i as usize], &acc)
            })
        };
        let i = pack(2);
        let j = test(&pick(&i)).ite(&pack(3), &pack(1));
        let k = test(&pick(&j)).ite(&j, &test(&pick(&i)).ite(&i, &pack(0)));
        let offsets = [i, j, k];
        let mut replies = vec![Reply {
            import: 1,
            word: table.clone(),
            trap: Bool::new_const("table failed"),
        }];
        replies.extend(offsets.iter().enumerate().map(|(i, v)| Reply {
            import: 0,
            word: pick(v),
            trap: Bool::new_const(format!("probe {i} failed")),
        }));
        let (actual, events) = module.scripted("run", std::slice::from_ref(&key), &replies);
        let valid = tagged(&key);
        let mut wrong = vec![differs(&events[0], &valid, &[pack(0), pack(4)])];
        for (i, v) in data.iter().enumerate() {
            wrong.push(Bool::and(&[
                valid.clone(),
                events[0].word_at(i as u64 * 8).ne(v),
            ]));
        }
        let mut live = Bool::and(&[valid, replies[0].trap.not()]);
        for (i, offset) in offsets.into_iter().enumerate() {
            wrong.push(differs(&events[i + 1], &live, &[table.clone(), offset]));
            live = Bool::and(&[live, replies[i + 1].trap.not()]);
        }
        wrong.push(inequivalence(
            actual,
            Outcome {
                word: index.concat(u32v(4)),
                trap: live.not(),
            },
        ));
        unsat(&format!("partition_point {relation}"), Bool::or(&wrong));
    }
}
