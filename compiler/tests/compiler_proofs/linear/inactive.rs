//! A whole-slice update needs no inactive prefix or suffix append.
use super::*;
use wasmparser::Operator;

#[test]
fn whole_view_omits_dead_joins_and_keeps_the_live_snapshot() {
    let mut bytes = kernel(
        "u32",
        "let mut row=[a,b];let old=row;let r=&mut row[..2];r[n as usize]=7;row[0]^old[1]",
    );
    let xs = args();
    let [a, b, i] = &xs;
    let n = i.extract(63, 32);
    let first = n.eq(u32v(0)).ite(&u32v(7), &a.extract(63, 32));
    let wrong = |bytes: &[u8]| {
        inequivalence(
            Module::parse(bytes).run("run", &xs),
            Outcome {
                word: first.bvxor(b.extract(63, 32)).concat(u32v(4)),
                trap: Bool::or(&[valid(&xs).not(), n.bvuge(u32v(2))]),
            },
        )
    };
    unsat(
        "whole mutable view, live bounds and old value",
        wrong(&bytes),
    );
    // There is exactly one memory copy, the live word replacement.
    // A retained append needs two more copies. Drop all operands in
    // place of that sole copy and witness a lost, untouched first word.
    views::mutate_one(
        &mut bytes,
        |op| matches!(op, Operator::MemoryCopy { .. }),
        &[0xfc, 0x0a, 0, 0],
        &[0x1a, 0x1a, 0x1a, 0x01],
    );
    let witness = Bool::and(&[valid(&xs), n.eq(u32v(1)), wrong(&bytes)]);
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
}

#[test]
fn dynamic_edges_and_an_active_zero_divisor_still_trap() {
    let [_, b, k] = args();
    let n = k.extract(63, 32);
    expect_memory(
        "prefix endpoints still checked",
        "let mut row=[a,b];let r=&mut row[..n as usize];r[0]=7;row[1]",
        "u32",
        b,
        Bool::or(&[n.eq(u32v(0)), n.bvugt(u32v(2))]),
    );
    expect_memory(
        "active division in full range still executes",
        "let mut row=[a,b];let r=&mut row[..2];r[0]=n/0u32;row[1]",
        "u32",
        word(0),
        Bool::from_bool(true),
    );
}

#[test]
fn first_rows_preserve_the_original_snapshot_remainder_and_later_writes() {
    let [a, b, n] = args();
    let x = a.extract(63, 32);
    let y = b.extract(63, 32);
    let z = n.extract(63, 32);
    expect_memory(
        "in-place row update with a leading remainder",
        "let mut row=[a,b,n];let old=row;
         let (head,whole)=row.as_rchunks_mut::<2>();whole[0][1]^=head[0];
         row[2].wrapping_sub(old[1])",
        "u32",
        z.bvxor(&x).bvsub(&y).concat(u32v(4)),
        Bool::from_bool(false),
    );
    expect_memory(
        "write through a flat view keeps two immutable rows distinct",
        "let mut rows=[[a,b],[n,3u32]]; let old=rows;
         let flat=rows.as_flattened_mut(); flat[0]^=flat[2];
         rows[0][0].wrapping_sub(old[0][1])",
        "u32",
        x.bvxor(&z).bvsub(&y).concat(u32v(4)),
        Bool::from_bool(false),
    );
}

#[test]
fn a_short_row_can_be_missing_even_when_capacity_is_positive() {
    let [a, _, n] = args();
    let index = n.extract(63, 32);
    expect_memory(
        "optional first row, empty or partial row and end guard",
        "let row=[a,b]; let prefix=&row[..n as usize]; let (rows,rest)=prefix.as_chunks::<2>();
         if rows.len()==0 { rest.len() as u32 } else { rows[0][0] }",
        "u32",
        index.eq(u32v(2)).ite(&a, &n),
        index.bvugt(u32v(2)),
    );
}
