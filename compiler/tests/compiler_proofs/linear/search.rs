//! Decode the actual bounded loops. Derive the answers from prefix
//! membership and the first inversion, independently of the loop IR.
use super::*;
use wasmparser::Operator;

fn check(label: &str, body: &str, answer: BV, capacity: u32, iterations: u8) {
    let bytes = kernel("u32", body);
    let xs = args();
    let limit = xs[2].extract(63, 32);
    let trap = Bool::or(&[valid(&xs).not(), limit.bvugt(u32v(capacity))]);
    let result = answer.concat(u32v(4));
    let expected = Outcome {
        word: result.clone(),
        trap: trap.clone(),
    };
    require_unsat(
        label,
        memory_solver_for(inequivalence(
            Module::parse(&bytes).run("run", &xs),
            expected,
        )),
    );

    // Neither closed loop allocates in the body. Its private counter
    // therefore advances by one. Shorten its signed LEB initial count
    // without changing branch structure, input checks or the loop body.
    let mut bad = bytes.clone();
    views::mutate_one(
        &mut bad,
        |op| matches!(op, Operator::I64Const { value } if *value == -i64::from(iterations)),
        &[0x42, 128 - iterations],
        &[0x42, 129 - iterations],
    );
    let changed = Module::parse(&bad).run("run", &xs);
    let solver = memory_solver_for(Bool::and(&[
        trap.not(),
        limit.eq(u32v(capacity)),
        changed.trap,
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let evaluate = |x: &BV| model.eval(x, true).unwrap().as_u64().unwrap() as i64;
    let input = xs.each_ref().map(evaluate);
    assert_eq!(fixed::try_replay(&bytes, input).unwrap(), evaluate(&result));
    assert!(fixed::try_replay(&bad, input).is_err());
}

const PARTITION: &str = "let row=[1u32,3,3,3,6,9];
         let mut calls=b;
         let rank=row[..n as usize].partition_point(|x|{
             calls=calls.wrapping_add(1);
             *x<=a
         });
         calls.wrapping_mul(8) | (rank as u32)";

#[test]
fn duplicate_partition_has_the_exact_boundary_and_probe_count() {
    let [key, seed, n] = args().map(|v| v.extract(63, 32));
    // A linear count of matching values is the upper partition of
    // every prefix. Count the last comparison, including on a singleton.
    let rank = [1, 3, 3, 3, 6, 9]
        .into_iter()
        .enumerate()
        .fold(u32v(0), |total, (i, value)| {
            let present = n.bvugt(u32v(i as u32));
            let matches = key.bvuge(u32v(value));
            total.bvadd(flag(Bool::and(&[present, matches]), 32))
        });
    let calls = [0, 1, 2, 4].into_iter().fold(seed, |total, threshold| {
        total.bvadd(flag(n.bvugt(u32v(threshold)), 32))
    });
    check(
        "partition boundary and callback state",
        PARTITION,
        calls.bvshl(u32v(3)).bvor(rank),
        6,
        3,
    );
}

#[test]
fn changing_only_the_halving_predicate_loses_the_duplicate_run() {
    let bytes = kernel("u32", PARTITION);
    let mut changed = bytes.clone();
    // The single loop contains one unsigned prefix comparison. Leave
    // both the prefix bounds checks and the endpoint probe unchanged.
    let inside = std::cell::Cell::new(false);
    views::mutate_one(
        &mut changed,
        |op| {
            match op {
                Operator::Loop { .. } => inside.set(true),
                Operator::Br { relative_depth: 1 } => inside.set(false),
                _ => {}
            }
            inside.get() && matches!(op, Operator::I64LeU)
        },
        &[0x58], // i64.le_u
        &[0x54], // i64.lt_u
    );
    let xs = args();
    let actual = Module::parse(&changed).run("run", &xs);
    let calls = xs[1].extract(63, 32).bvadd(u32v(4));
    let result = |rank| calls.bvshl(u32v(3)).bvor(u32v(rank)).concat(u32v(4));
    let solver = memory_solver_for(Bool::and(&[
        valid(&xs),
        xs[0].extract(63, 32).eq(u32v(3)),
        xs[2].extract(63, 32).eq(u32v(6)),
        actual.trap.not(),
        actual.word.ne(result(4)),
        actual.word.eq(result(1)),
    ]));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let evaluate = |x: &BV| model.eval(x, true).unwrap().as_u64().unwrap() as i64;
    let input = xs.each_ref().map(evaluate);
    assert_eq!(
        fixed::try_replay(&bytes, input).unwrap(),
        evaluate(&result(4))
    );
    assert_eq!(
        fixed::try_replay(&changed, input).unwrap(),
        evaluate(&result(1))
    );
}

#[test]
fn signed_key_scan_stops_at_the_first_inversion() {
    let [a, b, n] = args().map(|v| v.extract(63, 32));
    // In a,b,a,b a descent first occurs at position 1, position 2,
    // or never. No comparison is needed to consume the initial key.
    let second = Bool::and(&[n.bvuge(u32v(2)), a.bvsgt(&b)]);
    let third = Bool::and(&[n.bvuge(u32v(3)), a.bvslt(&b)]);
    let answer = second.ite(&u32v(2), &third.ite(&u32v(3), &n.bvor(u32v(8))));
    check(
        "sorted prefix and first failing key",
        "let row=[a,b,a,b];
         let mut calls=0u32;
         let sorted=row[..n as usize].is_sorted_by_key(|x|{
             calls+=1;
             *x as i32
         });
         if sorted { calls | 8 } else { calls }",
        answer,
        4,
        4,
    );
}
