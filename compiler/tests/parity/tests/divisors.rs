use super::Pair;

#[test]
fn split_checks_the_denominator_and_retains_the_remainder() {
    let p = Pair::new("divisors");
    for amount in [0u64, 1, 1 << 55, u64::MAX] {
        for members in [1u32, 7, u32::MAX] {
            let d = u64::from(members);
            p.returns("split", (amount, members), (amount / d, amount % d));
        }
        p.rejects("split", (amount, 0u32));
    }
}

#[test]
fn batch_rounding_avoids_an_overflow_at_maximum_capacity() {
    let p = Pair::new("divisors");
    for count in [0u32, 1, 7, 12, u32::MAX] {
        for capacity in [0u32, 1, 6, u32::MAX] {
            let expected = (capacity > 0 && count > 0).then(|| count.div_ceil(capacity));
            p.returns("batches", (count, capacity), expected);
        }
    }
}

#[test]
fn lot_conversion_checks_zero_and_wide_values() {
    let p = Pair::new("divisors");
    for n in [0u64, 1, u32::MAX as u64, 1 << 32, 1 << 55, u64::MAX] {
        p.returns("lot", (n,), u32::try_from(n).ok().filter(|x| *x != 0));
    }
}

#[test]
fn nonzero_reversal_excludes_the_signed_minimum() {
    let p = Pair::new("divisors");
    for n in [i64::MIN, i64::MIN + 1, -1, 0, 1, 1 << 55, i64::MAX] {
        p.returns("reverse", (n,), n.checked_neg().filter(|x| *x != 0));
    }
}

#[test]
fn allocation_masks_and_page_boundaries_preserve_high_bits() {
    let p = Pair::new("divisors");
    for x in [1u32, 3, 64, 257, 1 << 31, (1 << 31) + 1, u32::MAX] {
        p.returns(
            "mask",
            (x,),
            (
                x.leading_zeros(),
                x.trailing_zeros(),
                x.count_ones(),
                x.is_power_of_two(),
                x as i32,
            ),
        );
        let goal = u32::MAX - x / 2;
        p.returns(
            "capacity",
            (x, goal),
            (
                x.checked_next_power_of_two(),
                x.ilog2(),
                x.ilog10(),
                x.isqrt(),
                x.midpoint(goal),
            ),
        );
    }
    p.rejects("mask", (0u32,));
    p.rejects("capacity", (1u32, 0u32));
    p.rejects("capacity", (0u32, 1u32));
}

#[test]
fn exact_quotes_and_squares_differ_from_display_caps_on_overflow() {
    let p = Pair::new("divisors");
    for (price, count, fee) in [
        (5u32, 3u32, 7u32),
        (u32::MAX, 1, 0),
        (u32::MAX, 1, 1),
        (1 << 31, 2, 5),
        (u32::MAX, u32::MAX, 0),
    ] {
        let total = u64::from(price) * u64::from(count) + u64::from(fee);
        let exact = u32::try_from(total).ok();
        p.returns(
            "quote",
            (price, count, fee),
            (exact, exact.unwrap_or(u32::MAX)),
        );
    }
    for n in [1u32, 11, 65535, 65536, u32::MAX] {
        let exact = n.checked_mul(n);
        p.returns("square", (n,), (exact, exact.unwrap_or(u32::MAX)));
    }
    p.rejects("quote", (0u32, 1u32, 0u32));
    p.rejects("quote", (1u32, 0u32, 0u32));
    p.rejects("square", (0u32,));
}

#[test]
fn adjustments_observe_every_signed_overflow_policy() {
    let p = Pair::new("divisors");
    for n in [i32::MIN, i32::MIN + 1, -7, -1, 1, 9, i32::MAX] {
        let (absolute, fail) = n.overflowing_abs();
        p.returns(
            "magnitude",
            (n,),
            (
                n.checked_abs(),
                absolute,
                fail,
                n.saturating_abs(),
                n.wrapping_abs(),
                n.unsigned_abs(),
            ),
        );
        if fail {
            p.rejects("direction", (n,));
        } else {
            p.returns("direction", (n,), (n > 0, n < 0, n as u32, absolute));
        }
        let (reversed, fail) = n.overflowing_neg();
        p.returns(
            "reversal",
            (n,),
            (reversed, fail, n.saturating_neg(), n.wrapping_neg()),
        );
    }
    for entry in ["magnitude", "direction", "reversal"] {
        p.rejects(entry, (0i32,));
    }
}

#[test]
fn compact_orders_reject_unrepresentable_fields_instead_of_truncating() {
    let p = Pair::new("divisors");
    for price in [0u32, 1299, 65535, 65536, u32::MAX] {
        for lots in [0u32, 7, 255, 256] {
            for rush in [0u32, 1, 2] {
                let total =
                    (price <= 65535 && lots <= 255 && rush <= 1).then(|| price * lots + rush);
                p.returns("order", (price, lots, rush), total);
            }
        }
    }
}
