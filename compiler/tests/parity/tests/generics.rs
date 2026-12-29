use super::Pair;
use soroban_sdk::{vec, BytesN, Map};

#[test]
fn specialized_helpers_preserve_type_width_bounds_and_overflow() {
    let p = Pair::new("generics");
    for (n, delta) in [
        (0u32, i64::MIN),
        (1, -13),
        (99, 0),
        (100, 1),
        (101, 5),
        (u32::MAX, i64::MAX),
    ] {
        p.returns("bounds", (n, true, delta), (n.min(100), delta));
        p.returns("bounds", (n, false, delta), (7u32, 0i64));
        p.returns("total", (n, u32::MAX - n), u32::MAX);
        if n > 0 {
            p.rejects("total", (n, u32::MAX - n + 1));
        }
    }
}

#[test]
fn const_parameters_and_sdk_containers_retain_their_spec_types() {
    let p = Pair::new("generics");
    let e = p.env();
    let small = BytesN::from_array(e, &[0; 8]);
    let big = BytesN::from_array(e, &[255; 32]);
    p.returns("sizes", (&small, &big), (8u32, 32u32));
    p.rejects("sizes", (&big, &small));
    for n in [None, Some(0u32), Some(7), Some(u32::MAX)] {
        p.returns("singleton", (n,), vec![e, n.unwrap_or(0)]);
    }
    let mut m = Map::<u32, u64>::new(e);
    p.returns("vacant", (&m,), true);
    m.set(0, u64::MAX);
    p.returns("vacant", (&m,), false);
}
