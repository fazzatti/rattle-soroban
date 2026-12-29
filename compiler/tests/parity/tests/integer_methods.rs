//! Semantic differential gate for primitive math, independent of the SDK
//! method inventory. Capture resource differences alongside each outcome.
use super::{artifacts, compare_state, metrics, Pair, ScVal};
use soroban_sdk::xdr::{Int128Parts, UInt128Parts};
use std::{collections::BTreeSet, fs, io::Write};

fn value(bits: u128, width: u32, signed: bool) -> ScVal {
    let lo = bits as u64;
    let hi = (bits >> 64) as u64;
    match (width, signed) {
        (8 | 16 | 32, true) => ScVal::I32(lo as i32),
        (8 | 16 | 32, false) => ScVal::U32(lo as u32),
        (64, true) => ScVal::I64(lo as i64),
        (64, false) => ScVal::U64(lo),
        (128, true) => ScVal::I128(Int128Parts { lo, hi: hi as i64 }),
        (128, false) => ScVal::U128(UInt128Parts { lo, hi }),
        _ => unreachable!(),
    }
}

fn cases(args: &str, width: u32, signed: bool) -> BTreeSet<Vec<ScVal>> {
    let high = 1u128 << (width - 1);
    let max = high | (high - 1);
    let mut patterns = vec![
        (0, 0, 0),
        (1, 0, width),
        (0, 1, 1),
        (1, 1, 0),
        (3, 2, 2),
        (4, 2, 3),
        (7, 3, 4),
        (99, 10, 7),
        (100, 10, 8),
        (101, 10, 15),
        (144, 12, 16),
        (high, max, width - 1),
        (high, 1, width),
        (high, 0, width + 1),
        (high, high, 0),
        (high - 1, 1, 1),
        (high - 1, 2, 2),
        (high - 1, high, 31),
        (high + 1, high - 1, 32),
        (max, 2, 63),
        (max, max, 64),
        (max, 1, 127),
        (max, high, 128),
        (max, 0, u32::MAX),
        (max - 6, 3, 3),
        (max - 6, max - 2, 5),
        (1, high, 0),
        (2, max, 2),
        (1 << 55, 1 << 32, 36),
        (1 << 56, 1 << 55, 17),
        (1 << 64, 1 << 32, 64),
        (max, 1 << 64, 8),
        (max, u64::MAX.into(), 64),
        (1 << 64, (1 << 64) + 1, 0),
        (10u128.pow(38), 10, 38),
    ];
    let mut state = 0x543a_7e32_cdef_1023_9876_f021_5e87_22a5u128;
    let mut next = || {
        state ^= state << 23;
        state ^= state >> 19;
        state ^= state << 41;
        state
    };
    for _ in 0..12 {
        patterns.push((next(), next(), next() as u32));
    }
    let mut result = BTreeSet::new();
    for (i, (a, b, n)) in patterns.into_iter().enumerate() {
        let c = if a == max { max } else { next() };
        let d = if b == max { max } else { next() };
        let inputs = args
            .chars()
            .filter_map(|key| {
                Some(match key {
                    '-' | 'e' => return None,
                    'a' => value(a, width, signed),
                    'b' => value(b, width, signed),
                    'c' => value(c, width, signed),
                    'd' => value(d, width, signed),
                    'o' => value(b, width, !signed),
                    'f' => ScVal::Bool(i % 2 == 0),
                    'n' => ScVal::U32(n),
                    _ => panic!("unknown parameter {key}"),
                })
            })
            .collect::<Vec<_>>();
        if inputs.last() == Some(&ScVal::Bool(i % 2 == 0)) {
            let mut opposite = inputs.clone();
            *opposite.last_mut().unwrap() = ScVal::Bool(i % 2 != 0);
            result.insert(opposite);
        }
        result.insert(inputs);
    }
    result
}

#[test]
fn all_safe_stable_methods_match_their_rust_guest() {
    let table = fs::read_to_string(artifacts().join("cases.tsv")).unwrap();
    let mut report = fs::File::create(artifacts().join("integers.csv")).unwrap();
    writeln!(
        report,
        "type,method,case,success{}",
        metrics::resources::HEADER
    )
    .unwrap();
    let mut seen = BTreeSet::new();
    let mut sizes = metrics::Inventory::default();
    let mut calls = 0;
    let mut rejected = 0;
    for ty in [
        "int_i8",
        "int_u8",
        "int_i16",
        "int_u16",
        "int_isize",
        "int_usize",
        "int_i32",
        "int_u32",
        "int_i64",
        "int_u64",
        "int_i128",
        "int_u128",
    ] {
        let pair = Pair::new(ty);
        sizes.reference(ty);
        let signed = ty.starts_with("int_i");
        let width = ty[5..].parse().unwrap_or(32);
        for row in table.lines() {
            let [name, method, args]: [&str; 3] =
                row.split('\t').collect::<Vec<_>>().try_into().unwrap();
            if name != &ty[4..] {
                continue;
            }
            assert!(seen.insert((ty, method)));
            let mut success = false;
            let mut samples = cases(args, width, signed);
            if ty == "int_u8" && method.contains("ascii") {
                for b in 0..=255u32 {
                    if args == "ab" {
                        samples.insert(vec![ScVal::U32(b), ScVal::U32(b ^ 32)]);
                        samples.insert(vec![ScVal::U32(b), ScVal::U32(b)]);
                    } else {
                        samples.insert(vec![ScVal::U32(b)]);
                    }
                }
            }
            for (i, inputs) in samples.into_iter().enumerate() {
                let sdk = pair
                    .rust
                    .simulate(&pair.rust.address, method, &inputs, None);
                let rt = pair
                    .rattle
                    .simulate(&pair.rattle.address, method, &inputs, None);
                let reference = pair.rust.call(method, &inputs);
                let actual = pair.rattle.call(method, &inputs);
                assert_eq!(actual, reference, "{ty}.{method}({inputs:?})");
                compare_state(pair.rattle.state(), pair.rust.state());
                let fields = metrics::case(&pair, method, actual.is_ok(), rt, sdk);
                writeln!(report, "{name},{method},{i},{}{fields}", actual.is_ok()).unwrap();
                success |= actual.is_ok();
                calls += 1;
                rejected += usize::from(actual.is_err());
            }
            assert!(success, "no positive case for {ty}.{method}");
        }
        println!("Matched {ty}");
    }
    assert_eq!(seen.len(), 1325);
    sizes.save_sizes();
    metrics::finish_cases(calls);
    assert_eq!(seen.len(), table.lines().count());
    println!(
        "Matched {} integer methods on {calls} calls including {rejected} rejections",
        seen.len()
    );
}
