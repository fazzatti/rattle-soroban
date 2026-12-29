use super::*;
use adapters::u32val;

fn pool() -> Pool {
    Pool {
        hosts: vec!["bytes_new_from_linear_memory", "deserialize_from_bytes"],
        symbols: BTreeSet::from([(u32val(64), u32val(24)), (u32val(96), u32val(24))]),
        ..Default::default()
    }
}

fn literal(at: usize) -> Adapter {
    Adapter {
        ops: vec![K(u32val(at)), K(u32val(24)), I::Call(0), I::Call(1)],
        ..Default::default()
    }
}

#[test]
fn direct_symbols_require_registered_valid_spelling_and_true_host_sites() {
    let bytes = b"TokenNumber";
    let mut pool = Pool {
        offsets: BTreeMap::from([(bytes.to_vec(), 0)]),
        hosts: vec!["symbol_new_from_linear_memory"],
        data: bytes.to_vec(),
        ..Pool::default()
    };
    let key = (u32val(0), u32val(bytes.len()));
    assert!(direct(&pool, key));
    for other in [
        (0, key.1),
        (key.0, 0),
        (u32val(1), key.1),
        (key.0, u32val(10)),
        (key.0, u32val(9)),
        (key.0, u32val(33)),
        (key.0, key.1 + 1),
    ] {
        assert!(!direct(&pool, other));
    }
    let layout = Layout {
        uses: vec![2],
        ..Layout::default()
    };
    let ctor = || Adapter {
        ops: vec![K(key.0), K(key.1), I::Call(0), I::Call(7)],
        checks: vec![(3, 7)],
        ..Adapter::default()
    };
    let mut b = [ctor()];
    assert_eq!(reserve(&pool, &layout, &mut b, &[], 24, 48), 8);
    assert_eq!(b[0].checks, [(12, 7)]);
    assert!(matches!(b[0].ops[12], I::Call(7)));
    let mut b = [ctor()];
    b[0].checks.insert(0, (2, 0));
    assert_eq!(reserve(&pool, &layout, &mut b, &[], 24, 48), 0);
    pool.data[3] = b'-';
    pool.offsets.insert(pool.data.clone(), 0);
    assert!(!direct(&pool, key));
    assert_eq!(reserve(&pool, &layout, &mut [ctor()], &[], 24, 48), 0);
}

#[test]
fn shared_literals_respect_relocations_and_remaining_page_space() {
    let layout = Layout {
        uses: vec![1, 2],
        ..Default::default()
    };
    let mut b = literal(64);
    b.ops.push(I::Call(42));
    b.ops.extend(literal(64).ops);
    b.ops.push(I::Call(43));
    b.checks = vec![(4, 0), (9, 1)];
    let mut bodies = [b, literal(96)];
    assert_eq!(reserve(&pool(), &layout, &mut bodies, &[], 144, 65528), 8);
    assert_eq!(bodies[0].checks, [(13, 0), (27, 1)]);
    assert!(matches!(bodies[0].ops[13], I::Call(42)));
    assert!(matches!(bodies[0].ops[27], I::Call(43)));
    assert_eq!(
        bodies[0]
            .ops
            .iter()
            .filter(|op| matches!(op,I::I64Store(arg) if arg.offset==144))
            .count(),
        2
    );
    assert_eq!(bodies[1].ops.len(), 4);
    let mut bodies = [literal(64), literal(96)];
    let more = Layout {
        uses: vec![2, 3],
        ..Default::default()
    };
    assert_eq!(reserve(&pool(), &more, &mut bodies, &[], 144, 65520), 16);
    assert!(matches!(bodies[1].ops[1],I::I64Load(arg) if arg.offset==144));
    assert!(matches!(bodies[0].ops[1],I::I64Load(arg) if arg.offset==152));
}

#[test]
fn no_cache_for_observable_dynamic_unrecognized_and_one_shot_values() {
    let mut layout = Layout {
        uses: vec![1],
        ..Default::default()
    };
    assert_eq!(
        reserve(&pool(), &layout, &mut [literal(64)], &[], 192, 264),
        0
    );
    layout.uses[0] = 2;
    let mut space = linear::Space::default();
    space.observes_handles = true;
    assert_eq!(
        reserve(&pool(), &layout, &mut [literal(64)], &[space], 192, 264),
        0
    );
    for (start, total) in [(193, 264), (192, 65529)] {
        assert_eq!(
            reserve(&pool(), &layout, &mut [literal(64)], &[], start, total),
            0
        );
    }
    let mut dynamic = literal(64);
    dynamic.dynamic.push(1);
    let mut indirect = literal(64);
    indirect.checks.push((3, 0));
    indirect.ops[3] = I::Call(u32::MAX);
    let mut reordered = literal(64);
    reordered.ops.swap(2, 3);
    let mut wrong = literal(64);
    wrong.ops[3] = I::Call(0);
    for b in [dynamic, indirect, reordered, wrong, literal(72)] {
        assert_eq!(reserve(&pool(), &layout, &mut [b], &[], 192, 264), 0);
    }
}
