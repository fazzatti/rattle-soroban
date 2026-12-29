//! Quotient bound for the upper limb of each logarithm power.
//! Check the bound independently of the compiler's integer model.
use super::*;
use replay::{guest, Answer};
use z3::ast::Int;

#[test]
fn one_quotient_bounds_every_upper_product_and_the_low_carry_is_separate() {
    // Q and R are precisely the quotient and remainder of MAX / b.
    // A larger high digit must overflow before any low carry is added.
    let [h, b, q, r] = ["h", "b", "q", "r"].map(Int::new_const);
    let max = Int::from(u64::MAX);
    let wrong = h.gt(&q).xor((&h * &b).gt(&max));
    unsat(
        "high digit exceeds floor(MAX/base) exactly on multiplication overflow",
        Bool::and(&[
            h.ge(0),
            h.le(&max),
            b.ge(2),
            b.le(&max),
            q.ge(0),
            r.ge(0),
            r.lt(&b),
            max.eq(&q * &b + &r),
            wrong,
        ]),
    );
    let [product, carry] = ["top", "carry"].map(|id| BV::new_const(id, 64));
    let sum = product.bvadd(&carry);
    let exact = product.zero_ext(1).bvadd(carry.zero_ext(1));
    unsat(
        "carry from the lower half independently overflows the upper sum",
        exact.ne(flag(sum.bvult(&product), 1).concat(sum)),
    );
}

fn kernel(f: Format, checked: bool) -> Vec<u8> {
    let ty = f.ty;
    let (out, op) = if checked {
        (
            format!("Option<{ty}>"),
            format!("x.checked_ilog(y).map(|n|n as {ty})"),
        )
    } else {
        (ty.to_string(), format!("x.ilog(y) as {ty}"))
    };
    compile(&format!("x:{ty},y:{ty}"), &out, &op)
}

#[test]
fn wide_log_boundaries_match_rust_on_each_side_of_exact_powers() {
    let bases = [
        0,
        1,
        2,
        3,
        5,
        10,
        257,
        1 << 32,
        (1 << 64) - 1,
        1 << 64,
        (1 << 64) + 1,
        1 << 127,
        u128::MAX,
    ];
    for f in [FORMATS[2], FORMATS[3]] {
        for checked in [false, true] {
            let bytes = kernel(f, checked);
            let mut call = guest(f, &bytes);
            for base in bases {
                let mut values = vec![
                    0,
                    1,
                    (1 << 55) - 1,
                    1 << 55,
                    1 << 56,
                    (1 << 64) - 1,
                    1 << 64,
                    (1 << 127) - 1,
                    1 << 127,
                    u128::MAX,
                ];
                if base >= 2 {
                    let mut power = 1u128;
                    while let Some(next) = power.checked_mul(base) {
                        values.extend([next - 1, next, next.saturating_add(1)]);
                        power = next;
                    }
                }
                values.sort_unstable();
                values.dedup();
                for x in values {
                    let result = if f.signed {
                        (x as i128).checked_ilog(base as i128)
                    } else {
                        x.checked_ilog(base)
                    };
                    let expected = match result {
                        Some(n) => Answer::Value(u128::from(n)),
                        None if checked => Answer::Absent,
                        None => Answer::Trap,
                    };
                    assert_eq!(
                        call(x, base),
                        expected,
                        "{} checked={checked} x={x} base={base}",
                        f.ty
                    );
                }
            }
        }
    }
}

#[test]
fn moving_the_quotient_bound_to_zero_stops_one_limb_too_early() {
    let f = FORMATS[2];
    let mut bytes = kernel(f, false);
    let x = 1u128 << 65;
    assert_eq!(guest(f, &bytes)(x, 2), Answer::Value(65));
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for w in ops.windows(3) {
            if matches!(
                (&w[0].0, &w[1].0, &w[2].0),
                (Op::I64Const { value: -1 }, Op::LocalGet { .. }, Op::I64DivU)
            ) {
                sites.push(w[0].1);
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let at = sites[0];
    assert_eq!(&bytes[at..at + 2], &[0x42, 0x7f]);
    bytes[at + 1] = 0;
    assert_eq!(guest(f, &bytes)(x, 2), Answer::Value(64));
}
