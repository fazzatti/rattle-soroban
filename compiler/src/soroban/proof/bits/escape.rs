//! Specify the printable character at each index with integer arithmetic,
//! independent of the generated CLZ and variable-shift instructions.
use super::*;

pub(super) fn width(x: &Int) -> Int {
    (1..6).rev().fold(Int::from(10), |n, d| {
        x.lt(1u32 << (4 * d)).ite(&Int::from(4 + d), &n)
    })
}

pub(super) fn at(args: &[Value]) -> Int {
    let x = &args[0].raw;
    let i = &args[1].raw;
    let n = &args[2].raw;
    let second = &args[3].raw;
    let position = (n - Int::from(2) - i).modulo(8);
    let digit = (1..8).fold(x.modulo(16), |rest, k| {
        position
            .eq(k)
            .ite(&x.div(1u32 << (4 * k)).modulo(16), &rest)
    });
    let hex = &digit + digit.lt(10).ite(&Int::from(48), &Int::from(87));
    let rendered = i.eq(n - Int::from(1)).ite(&Int::from(125), &hex);
    let rendered = i.eq(2).ite(&Int::from(123), &rendered);
    let rendered = i.eq(1).ite(&Int::from(117), &rendered);
    let rendered = n.eq(2).ite(second, &rendered);
    let rendered = i.eq(0).ite(&Int::from(92), &rendered);
    n.eq(1).ite(x, &rendered)
}
