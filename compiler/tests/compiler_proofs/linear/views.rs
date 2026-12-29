//! Closed kernels must have no host imports. Check the one host exit
//! separately against a real Wasmi memory and an opaque BytesObject reply.
use super::*;
use wasmparser::{Operator, Parser, Payload};

pub(super) fn mutate_one(
    bytes: &mut [u8],
    find: impl Fn(&Operator<'_>) -> bool,
    old: &[u8],
    new: &[u8],
) {
    let mut sites = vec![];
    for section in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = section.unwrap() {
            for step in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                let (op, i) = step.unwrap();
                if find(&op) {
                    sites.push(i);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0];
    assert_eq!(&bytes[at..at + old.len()], old);
    bytes[at..at + old.len()].copy_from_slice(new);
}

#[test]
fn one_sided_mutable_cuts_evaluate_once_and_advance_only_on_success() {
    let [_, b, n] = args();
    let index = n.extract(63, 32);
    let b = b.extract(63, 32);
    // Cut at zero: front and next are distinct. Cut at one: front
    // takes both and there is no next. Otherwise next is the old first.
    let result = index.eq(u32v(0)).ite(
        &b.bvsub(u32v(7)),
        &index.eq(u32v(1)).ite(&u32v(0), &u32v(7).bvsub(&b)),
    );
    expect_memory(
        "inclusive cut, cursor after a failed cut and untouched neighbors",
        r#"let mut row=[31u32,a,b,59];
           let mut rest=&mut row[1..3];
           let mut calls=0u32;
           if let Some(front)=rest.split_off_mut(..={calls+=1;n as usize}) {
               front[0]=b;
           }
           if let Some(next)=rest.split_off_first_mut() { *next=7; }
           assert!(calls==1 && row[0]==31 && row[3]==59);
           row[1].wrapping_sub(row[2])"#,
        "u32",
        result.concat(u32v(4)),
        Bool::from_bool(false),
    );
}

#[test]
fn an_inclusive_cut_at_length_is_absent_without_computing_a_bad_slice() {
    let mut bytes = kernel(
        "u32",
        "let row=[a,b];let mut rest=row.as_slice();let _=rest.split_off(..=n as usize);rest.len() as u32",
    );
    let xs = args();
    let n = xs[2].extract(63, 32);
    let length = n.bvult(u32v(2)).ite(&u32v(1).bvsub(&n), &u32v(2));
    let mismatch = |module: &[u8]| {
        inequivalence(
            Module::parse(module).run("run", &xs),
            Outcome {
                word: length.concat(u32v(4)),
                trap: valid(&xs).not(),
            },
        )
    };
    unsat("inclusive endpoint even at usize::MAX", mismatch(&bytes));

    // Relax only the endpoint test. A cut at length now attempts to
    // shorten the slice past its end instead of returning None.
    let original = bytes.clone();
    // A checked n+1 now has its own unsigned overflow comparison.
    // The endpoint chooses a branch. It never guards an immediate trap.
    let mut endpoints = vec![];
    for section in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let instructions = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for window in instructions.windows(3) {
            if let [(Operator::I64LtU, at), (Operator::If { .. }, _), (next, _)] = window {
                if !matches!(next, Operator::Unreachable) {
                    endpoints.push(*at);
                }
            }
        }
    }
    let [at] = endpoints.as_slice() else {
        panic!("expected one endpoint comparison: {endpoints:?}")
    };
    assert_eq!(bytes[*at], 0x54);
    bytes[*at] = 0x58;
    let boundary = Bool::and(&[valid(&xs), n.eq(u32v(2)), mismatch(&bytes)]);
    assert_eq!(solver_for(boundary).check(), SatResult::Sat);
    let two = (2i64 << 32) | 4;
    let input = [4, 4, two];
    assert_eq!(fixed::try_replay(&original, input).unwrap(), two);
    assert!(fixed::try_replay(&bytes, input).is_err());
}

#[test]
fn an_indexed_write_without_a_slice_preserves_aliases_and_untouched_words() {
    let mut bytes = kernel(
        "u32",
        "let mut row=[a,b];let old=row;row[n as usize]=a;old[1]^row[1]",
    );
    let [a, b, i] = args();
    let n = i.extract(63, 32);
    let changed = a.extract(63, 32).bvxor(b.extract(63, 32));
    let xs = [a, b, i];
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: n.eq(u32v(1)).ite(&changed, &u32v(0)).concat(u32v(4)),
                trap: Bool::or(&[valid(&xs).not(), n.bvuge(u32v(2))]),
            },
        )
    };
    unsat("fixed array copy before write", mismatch(&bytes));
    // Removing the snapshot copy leaves the second element uninitialized
    // when the first is overwritten. Keep the mutated module well typed.
    mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::MemoryCopy { .. }),
        &[0xfc, 0x0a, 0, 0],
        &[0x1a, 0x1a, 0x1a, 0x01],
    );
    let witness = Bool::and(&[valid(&xs), n.eq(u32v(0)), mismatch(&bytes)]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
}

#[test]
fn result_tag_distinguishes_a_hit_from_an_insertion_point_of_zero() {
    let mut bytes = kernel(
        "u32",
        "let row=[a];let s=&row[..];match s.binary_search(&n){Err(i)=>i as u32,_=>b}",
    );
    let xs = args();
    let x = xs[0].extract(63, 32);
    let target = xs[2].extract(63, 32);
    let insertion = flag(target.bvugt(&x), 32).concat(u32v(4));
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: target.eq(&x).ite(&xs[1], &insertion),
                trap: valid(&xs).not(),
            },
        )
    };
    unsat("search status and insertion index", mismatch(&bytes));
    // Reading the status a second time must not stand in for the index.
    mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::I64Load { memarg } if memarg.offset == 8),
        &[0x29, 3, 8],
        &[0x29, 3, 0],
    );
    let witness = Bool::and(&[valid(&xs), target.bvugt(&x), mismatch(&bytes)]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
}

#[test]
fn mapped_disjoint_writes_run_only_on_success_even_with_zero_payloads() {
    let [a, b, n] = args();
    let first = a.extract(63, 32);
    let second = b.extract(63, 32);
    let ok = Bool::and(&[
        first.bvult(u32v(2)),
        second.bvult(u32v(2)),
        first.ne(&second),
    ]);
    let selected = |i| first.eq(u32v(i)).ite(&u32v(8), &u32v(9)).concat(u32v(4));
    let failure = u32v(1).concat(u32v(4));
    let zero = u32v(0).concat(u32v(4));
    let xs = [a, b, n];
    // Inspect both positions on failure as well as on success. A
    // successful zero and the failure path must have different statuses.
    for (expression, word) in [
        ("status", ok.ite(&zero, &failure)),
        ("row[0]", ok.ite(&selected(0), &xs[2])),
        ("row[1]", ok.ite(&selected(1), &zero)),
    ] {
        let bytes = kernel(
            "u32",
            &format!(
                "let mut row=[n,0u32];
             let status=row.get_disjoint_mut([a as usize,b as usize])
                 .map(|[x,y]|{{*x=8;*y=9;0u32}}).unwrap_or(1);
             {expression}"
            ),
        );
        let expected = Outcome {
            word,
            trap: valid(&xs).not(),
        };
        let actual = Module::parse(&bytes).run("run", &xs);
        require_unsat(
            &format!("disjoint writes {expression}"),
            memory_solver_for(inequivalence(actual, expected)),
        );
    }
}

const HANDLE: i64 = (0x151 << 32) | 72;
const ROW: [u8; 12] = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];

#[test]
fn an_incoming_fixed_object_keeps_the_host_checks_and_original_write_trace() {
    use crate::wasm::{Event, Reply};
    // Same final chain as a local array, but the caller supplied an SDK
    // handle. Validate both tags and both lengths, even if the host were
    // to return a malformed reply. No private address can satisfy this trace.
    let bytes = compile(
        "e:Env,input:BytesN<4>",
        "Bytes",
        "let mut row=input.to_array();row[1]=4;Bytes::from_slice(&e,&row)",
    );
    let module = Module::with_imports(&bytes, &[("b", "8", 1), ("b", "5", 3)]);
    let [input, old_len, updated, new_len] =
        ["input", "old_len", "updated", "new_len"].map(|s| BV::new_const(s, 64));
    let [read_fail, put_fail, reread_fail] =
        ["read_fail", "put_fail", "reread_fail"].map(Bool::new_const);
    let byte_handle = |v: &BV| v.extract(31, 0).eq(u32v(72));
    let four = u32v(4).concat(u32v(4));
    let read = byte_handle(&input);
    let put = Bool::and(&[read.clone(), read_fail.not(), old_len.eq(&four)]);
    let reread = Bool::and(&[put.clone(), put_fail.not(), byte_handle(&updated)]);
    let success = Bool::and(&[reread.clone(), reread_fail.not(), new_len.eq(&four)]);
    let (actual, events) = module.scripted(
        "run",
        std::slice::from_ref(&input),
        &[
            Reply {
                import: 0,
                word: old_len,
                trap: read_fail,
            },
            Reply {
                import: 1,
                word: updated.clone(),
                trap: put_fail,
            },
            Reply {
                import: 0,
                word: new_len,
                trap: reread_fail,
            },
        ],
    );
    let mismatch = |event: &Event, live: Bool, expected: &[BV]| {
        assert_eq!(event.args.len(), expected.len());
        let differences = event
            .args
            .iter()
            .zip(expected)
            .map(|(a, b)| a.ne(b))
            .collect::<Vec<_>>();
        Bool::or(&[
            live.xor(&event.enabled),
            Bool::and(&[live, Bool::or(&differences)]),
        ])
    };
    unsat(
        "SDK BytesN length and mutation boundaries",
        Bool::or(&[
            mismatch(&events[0], read, std::slice::from_ref(&input)),
            mismatch(&events[1], put, &[input, u32v(1).concat(u32v(4)), four]),
            mismatch(&events[2], reread, std::slice::from_ref(&updated)),
            inequivalence(
                actual,
                Outcome {
                    word: updated,
                    trap: success.not(),
                },
            ),
        ]),
    );
}

fn tagged(n: u32) -> i64 {
    (i64::from(n) << 32) | 4
}

struct Output {
    bytes: Option<[u8; 12]>,
    reply: Option<i64>,
}

enum Trial {
    Original,
    ReadsTag,
    WrongWidth,
}

// The output helper uses a dynamic byte loop. Wasmi executes it, including
// the branch depths and the byte loads/stores, without replacing the loop
// with a summary or extending the symbolic interpreter's supported subset.
fn replay(bytes: &[u8], trial: Trial) {
    use wasmi::{Caller, Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    assert_eq!(module.imports().count(), 1);
    let mut store = Store::new(
        &engine,
        Output {
            bytes: None,
            reply: Some(HANDLE),
        },
    );
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "b",
            "3",
            |mut caller: Caller<'_, Output>, pos: i64, n: i64| {
                assert_eq!(pos as u32, 4);
                assert_eq!((pos >> 32) & 7, 0);
                assert_eq!(n, tagged(ROW.len() as u32));
                let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                let mut payload = [0u8; ROW.len()];
                memory
                    .read(&caller, (pos >> 32) as usize, &mut payload)
                    .unwrap();
                assert!(caller.data_mut().bytes.replace(payload).is_none());
                caller
                    .data()
                    .reply
                    .ok_or_else(|| wasmi::Error::new("allocation failed"))
            },
        )
        .unwrap();
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64), i64>(&store, "run")
        .unwrap();
    if matches!(trial, Trial::WrongWidth) {
        assert!(run.call(&mut store, (tagged(1), tagged(0))).is_err());
        assert!(store.data().bytes.is_none());
        return;
    }
    for i in 0..ROW.len() {
        for value in 0..=255u32 {
            let mut expected = ROW;
            expected[i] = value as u8;
            let input = (tagged(0x8000_ff00 | value), tagged(i as u32));
            assert_eq!(run.call(&mut store, input).unwrap(), HANDLE);
            let actual = store.data_mut().bytes.take().unwrap();
            if matches!(trial, Trial::ReadsTag) {
                assert_ne!(actual, expected);
                return;
            }
            assert_eq!(actual, expected);
        }
    }
    for args in [
        (tagged(1) | 0x100, tagged(0)),
        (tagged(1), tagged(0) | 1),
        (tagged(1), tagged(ROW.len() as u32)),
        (tagged(1), tagged(u32::MAX)),
    ] {
        assert!(run.call(&mut store, args).is_err());
        assert!(store.data().bytes.is_none());
    }
    for reply in [None, Some(HANDLE | 0x100), Some((1 << 32) | 75)] {
        store.data_mut().reply = reply;
        assert!(run.call(&mut store, (tagged(1), tagged(0))).is_err());
        assert_eq!(store.data_mut().bytes.take(), Some(ROW));
    }
}

#[test]
fn only_the_compacted_bytes_cross_the_host_boundary_once() {
    let mut bytes = compile(
        "e:Env,v:u32,n:u32",
        "Bytes",
        "let mut row=[1u8,2,3,4,5,6,7,8,9,10,11,12];
         row[n as usize]=v as u8;Bytes::from_slice(&e,&row)",
    );
    replay(&bytes, Trial::Original);
    let mut wrong_width = bytes.clone();
    mutate_one(
        &mut wrong_width,
        |op| matches!(op, Operator::I64Const { value: 12 }),
        &[0x42, 12],
        &[0x42, 11],
    );
    replay(&wrong_width, Trial::WrongWidth);
    // Load the tag instead of the first little-endian payload byte.
    mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::I32Load8U { memarg } if memarg.offset == 4),
        &[0x2d, 0, 4],
        &[0x2d, 0, 0],
    );
    replay(&bytes, Trial::ReadsTag);
}
