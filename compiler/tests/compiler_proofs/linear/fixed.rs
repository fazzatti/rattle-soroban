//! Private array arguments keep a distinct lifetime from a callee's
//! temporary array. Observe every input word without trusting IR replay.
use super::*;
use wasm_encoder::{Encode, Instruction};
use wasmparser::Operator;

fn overlap(bytes: &mut [u8]) {
    // This closed kernel has two 16-byte snapshots and an empty data
    // pool. Redirect the sorted leaf snapshot over the caller's input.
    let address = |base: i64| (2_i64 << 32) | base;
    let mut old = vec![];
    let mut new = vec![];
    Instruction::I64Const(address(16)).encode(&mut old);
    Instruction::I64Const(address(0)).encode(&mut new);
    views::mutate_one(
        bytes,
        |op| matches!(op,Operator::I64Const{value} if *value==address(16)),
        &old,
        &new,
    );
}

fn replay(bytes: &[u8], input: [i64; 3]) -> i64 {
    try_replay(bytes, input).unwrap()
}

pub(super) fn try_replay(bytes: &[u8], [a, b, i]: [i64; 3]) -> Result<i64, wasmi::Error> {
    use wasmi::{Engine, Linker, Store};
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut store = Store::new(&engine, ());
    let instance = Linker::new(&engine)
        .instantiate_and_start(&mut store, &module)
        .unwrap();
    instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "run")
        .unwrap()
        .call(&mut store, (a, b, i))
}

#[test]
fn an_immutable_private_argument_survives_temporary_sorted_storage() {
    let mut bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
fn pick<T:Ord+Copy, const N:usize>(items:[T;N], i:u32)->T {
    let mut sorted=items;
    sorted.sort_unstable();
    sorted[i as usize]
}
#[contract] pub fn run(a:u32,b:u32,i:u32)->u32
reads {}
traps_if { i >= 2 }
{
    let original=[a,b];
    let sorted=pick(original,i);
    sorted ^ original[i as usize]
}"#,
    );
    let xs = args();
    let [a, b, i] = xs.each_ref().map(|x| x.extract(63, 32));
    // For either valid index a two-element sort changes the selected
    // word iff the original order was strictly descending.
    let answer = a.bvugt(&b).ite(&a.bvxor(&b), &u32v(0)).concat(u32v(4));
    let trap = Bool::or(&[valid(&xs).not(), i.bvuge(u32v(2))]);
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: answer.clone(),
                trap: trap.clone(),
            },
        )
    };
    require_unsat(
        "fixed private array and caller snapshot",
        memory_solver_for(mismatch(&bytes)),
    );
    let original = bytes.clone();
    overlap(&mut bytes);
    let witness = Bool::and(&[trap.not(), a.bvugt(&b), mismatch(&bytes)]);
    let solver = memory_solver_for(witness);
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let input = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    let expected = (input[0] ^ input[1]) | 4;
    assert_ne!(expected, 4);
    assert_eq!(replay(&original, input), expected);
    assert_eq!(replay(&bytes, input), 4);
}

#[test]
fn optional_words_are_validated_before_a_generic_read() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
use core::num::NonZeroU32;
fn pick<T:Copy,const N:usize>(items:[T;N],i:u32)->T {items[i as usize]}
#[contract]pub fn run(a:u32,b:u32,i:u32)->u32
reads {}
traps_if { a!=0 && b!=0 && i>=2 }
{
    let values=[a,b].map(NonZeroU32::new);
    if values.iter().any(Option::is_none) { return 0; }
    pick(values.map(Option::unwrap),i).get()
}"#,
    );
    let xs = args();
    let [a, b, i] = xs.each_ref().map(|x| x.extract(63, 32));
    let absent = Bool::or(&[a.eq(u32v(0)), b.eq(u32v(0))]);
    let result = absent.ite(&u32v(0), &i.eq(u32v(0)).ite(&a, &b));
    let trap = Bool::or(&[
        valid(&xs).not(),
        Bool::and(&[absent.not(), i.bvuge(u32v(2))]),
    ]);
    require_unsat(
        "Option<NonZeroU32> through fixed array leaf",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: result.concat(u32v(4)),
                trap,
            },
        )),
    );
}

#[test]
fn private_literal_read_uses_the_checked_offset_and_rejects_a_redirected_load() {
    let mut bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
fn pick<T:Copy>(pair:[T;2],right:bool)->T {
    let [x,y]=pair.each_ref();
    if right {*y} else {*x}
}
#[contract] pub fn run(a:u32,b:u32,n:u32)->u32 reads {} { pick([a,b],n!=0) }
"#,
    );
    let xs = args();
    let right = xs[2].extract(63, 32).ne(u32v(0));
    let answer = right.ite(&xs[1], &xs[0]);
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: answer.clone(),
                trap: valid(&xs).not(),
            },
        )
    };
    require_unsat(
        "literal read in a specialized leaf",
        memory_solver_for(mismatch(&bytes)),
    );
    // Keep the load valid and aligned. The mutant silently reads the
    // previous element when the caller requests the second element.
    let original = bytes.clone();
    views::mutate_one(
        &mut bytes,
        |op| matches!(op,Operator::I64Load{memarg} if memarg.offset==8),
        &[0x29, 3, 8],
        &[0x29, 3, 0],
    );
    let solver = memory_solver_for(Bool::and(&[valid(&xs), right, mismatch(&bytes)]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let witness = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_ne!(witness[0], witness[1]);
    assert_eq!(replay(&original, witness), witness[1]);
    assert_eq!(replay(&bytes, witness), witness[0]);
}

#[test]
fn a_second_private_snapshot_reads_from_its_own_low_address() {
    let bytes = kernel(
        "u32",
        r#"
        let lhs=[a,b];
        let rhs=[b,a,n];
        let [x,y]=lhs.each_ref();
        let [first,_,last]=rhs.each_ref();
        if *x<*y {*last} else {*first}
    "#,
    );
    let xs = args();
    let [a, b, n] = xs.each_ref().map(|x| x.extract(63, 32));
    let result = a.bvult(&b).ite(&n, &b);
    require_unsat(
        "relocated fixed array literal offsets",
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            Outcome {
                word: result.concat(u32v(4)),
                trap: valid(&xs).not(),
            },
        )),
    );
}

#[test]
fn checked_literal_offsets_fit_the_whole_reserved_interval() {
    // The encoder packs a length above the aligned low address.
    // Widen before adding so the bound does not presuppose no overflow.
    let [base, len, index] = args().map(|x| x.extract(31, 0));
    let descriptor = len.concat(&base);
    let start = base.zero_ext(32);
    let end = start.bvadd(len.zero_ext(32).bvmul(word(8)));
    let offset = index.zero_ext(32).bvmul(word(8));
    let low = descriptor.extract(31, 0).zero_ext(32);
    let address = low.bvadd(&offset);
    let last = address.bvadd(word(7));
    // Compare against the checked buffer adapter on its actual tagged
    // index. The shared data pool can relocate arrays past page zero.
    let key = index.concat(u32v(4));
    let payload = key.bvlshr(word(32));
    let checked = descriptor
        .extract(31, 0)
        .bvadd(payload.bvshl(word(3)).extract(31, 0))
        .zero_ext(32);
    let allowed = Bool::and(&[
        base.bvand(u32v(7)).eq(u32v(0)),
        len.bvule(u32v(8192)),
        end.bvule(word(1 << 32)),
        index.bvult(&len),
    ]);
    let broken = Bool::or(&[
        payload.bvuge(descriptor.bvlshr(word(32))),
        checked.ne(&address),
        address.bvult(&start),
        address.bvand(word(7)).ne(word(0)),
        last.bvuge(&end),
        last.bvuge(word(1 << 32)),
    ]);
    require_unsat(
        "fixed load Wasm32 bounds and alignment",
        solver_for(Bool::and(&[allowed, broken])),
    );
}

#[test]
fn packed_bounds_and_address_match_the_split_word_form_for_all_bits() {
    // No assumptions about address alignment, range or even the low
    // tag bits. Concatenation uses a descriptor as the position word.
    let [base, index, end] = args();
    let mask = word(u64::from(u32::MAX));
    let len = base.extract(63, 32);
    let i = index.extract(63, 32);
    let old_index = i.bvuge(&len);
    let old_end = end.extract(63, 32).bvugt(&len);
    let old_address = base.extract(31, 0).bvadd(i.bvmul(u32v(8)));
    let packed_index = index.bvor(&mask).bvuge(&base);
    let packed_end = end.bvand(mask.bvnot()).bvugt(&base);
    let packed_address = base
        .bvadd(index.bvlshr(word(32)).bvshl(word(3)))
        .extract(31, 0);
    unsat(
        "packed read, write and slice bounds and final address wrap",
        Bool::or(&[
            old_index.xor(packed_index),
            old_end.xor(packed_end),
            old_address.ne(packed_address),
        ]),
    );
}

#[test]
fn a_suffix_includes_the_last_word_but_rejects_its_exclusive_end() {
    let mut bytes = kernel(
        "u32",
        "let row=[a,b];let suffix=&row[1..];suffix[n as usize]",
    );
    let xs = args();
    let mismatch = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: xs[1].clone(),
                trap: Bool::or(&[valid(&xs).not(), xs[2].extract(63, 32).ne(u32v(0))]),
            },
        )
    };
    require_unsat(
        "emitted suffix at a nonzero offset",
        memory_solver_for(mismatch(&bytes)),
    );
    // Include one bit of the position payload in the mask. This changes
    // index zero into the one-past-the-end index of this suffix.
    let old = i64::from(u32::MAX);
    let mut expected = vec![];
    let mut replacement = vec![];
    Instruction::I64Const(old).encode(&mut expected);
    Instruction::I64Const(old | (1i64 << 32)).encode(&mut replacement);
    let original = bytes.clone();
    views::mutate_one(
        &mut bytes,
        |op| matches!(op,Operator::I64Const{value}if *value==old),
        &expected,
        &replacement,
    );
    let solver = memory_solver_for(mismatch(&bytes));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let witness = xs
        .each_ref()
        .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(witness[2], 4);
    assert_eq!(replay(&original, witness), witness[1]);
    assert!(try_replay(&bytes, witness).is_err());
}

#[test]
fn fixed_indices_read_the_saved_operands_only_until_the_row_is_reassigned() {
    let bytes = kernel(
        "u32",
        r#"let mut row=[a,b];
        let old=if n==0 { row[0] } else { row[1] };
        row[0]=n;
        old.wrapping_sub(row[0])"#,
    );
    let xs = args();
    let n = xs[2].extract(63, 32);
    let pick = n.eq(u32v(0)).ite(&xs[0], &xs[1]).extract(63, 32);
    let mismatch = |wasm: &[u8]| {
        inequivalence(
            Module::parse(wasm).run("run", &xs),
            Outcome {
                word: pick.bvsub(&n).concat(u32v(4)),
                trap: valid(&xs).not(),
            },
        )
    };
    require_unsat(
        "forwarded snapshot followed by a fresh read",
        memory_solver_for(mismatch(&bytes)),
    );
    // Look at the real two branches, not the optimizer's candidate set.
    let mut sites = vec![];
    for section in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::CodeSectionEntry(body) = section.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for w in ops.windows(4) {
                if let [(Operator::LocalGet { local_index: 0 }, at), (Operator::Else, _), (Operator::LocalGet { local_index: 1 }, _), (Operator::End, _)] =
                    w
                {
                    sites.push(*at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let mut changed = bytes.clone();
    changed[sites[0] + 1] = 1;
    let solver = memory_solver_for(Bool::and(&[valid(&xs), mismatch(&changed)]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let witness = xs
        .each_ref()
        .map(|v| model.eval(v, true).unwrap().as_u64().unwrap() as i64);
    assert_eq!(witness[2], 4);
    assert_eq!(replay(&bytes, witness), witness[0]);
    assert_eq!(replay(&changed, witness), witness[1]);
    assert_ne!(witness[0], witness[1]);
}
