use super::Pair;

#[test]
fn ring_sequences_wrap_while_allowances_saturate() {
    let p = Pair::new("counters");
    for current in [0u32, 1, 255, 1 << 31, u32::MAX - 1, u32::MAX] {
        for step in [0u32, 1, 2, u32::MAX] {
            p.returns(
                "advance",
                (current, step),
                (current.wrapping_add(step), current.saturating_add(step)),
            );
        }
        p.returns("square", (current,), current.saturating_mul(current));
    }
    for side in [65535u32, 65536] {
        p.returns("square", (side,), side.saturating_mul(side));
    }
    for (remaining, rate, units) in [
        (0u64, 0u64, 0u64),
        (100, 7, 3),
        (100, 5, 20),
        (100, 5, 30),
        (u64::MAX, 0, u64::MAX),
        (u64::MAX, 1 << 55, 33),
        (u64::MAX, 1 << 63, 2),
        (u64::MAX, u64::MAX, u64::MAX),
    ] {
        p.returns(
            "charge",
            (remaining, rate, units),
            remaining.saturating_sub(rate.saturating_mul(units)),
        );
    }
}

#[test]
fn signed_changes_distinguish_overflow_from_zero_division() {
    let p = Pair::new("counters");
    for x in [i32::MIN, i32::MIN + 1, -7, -1, 0, 1, 7, i32::MAX] {
        p.returns(
            "signal",
            (x,),
            (
                x.saturating_abs(),
                x.signum(),
                x > 0,
                x < 0,
                x.saturating_neg(),
            ),
        );
        for y in [i32::MIN, -3, -1, 0, 1, 7] {
            if y == 0 {
                p.rejects("ratio", (x, y));
            } else {
                p.returns(
                    "ratio",
                    (x, y),
                    (x.wrapping_div(y), x.wrapping_rem(y), x.saturating_div(y)),
                );
            }
            if let Some(expected) = x.checked_rem(y) {
                p.returns("remainder", (x, y), expected);
            } else {
                p.rejects("remainder", (x, y));
            }
        }
    }
}

#[test]
fn bit_order_and_unbounded_shift_counts_use_the_guest_width() {
    let p = Pair::new("counters");
    for bits in [0u32, 1, 0x1234_5678, 1 << 31, u32::MAX] {
        let opposite = 0x50ae_f87bu32;
        p.returns(
            "slots",
            (bits,),
            (
                bits.count_ones(),
                bits.count_zeros(),
                bits.leading_zeros(),
                bits.trailing_zeros(),
                bits.is_power_of_two(),
            ),
        );
        p.returns(
            "endian",
            (bits, opposite),
            (bits.swap_bytes(), opposite.swap_bytes()),
        );
        p.returns(
            "mirror",
            (bits, opposite),
            (
                bits.reverse_bits() & opposite,
                opposite.reverse_bits() & bits,
            ),
        );
        for by in [0u32, 4, 31, 32, 33, u32::MAX] {
            p.returns(
                "align",
                (bits, by),
                (
                    bits.rotate_left(by),
                    bits.rotate_right(by),
                    bits.swap_bytes(),
                ),
            );
            p.returns(
                "shift",
                (bits, by),
                (bits.wrapping_shl(by), bits.wrapping_shr(by)),
            );
        }
    }
}
