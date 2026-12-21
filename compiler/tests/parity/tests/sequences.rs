//! Reproducible multi-call tests use a third, small model for expected state.
//! The next input depends on the seed and step, never on either guest's answer.
use super::Pair;
use soroban_sdk::{symbol_short, Error};

pub(super) struct Sequence(pub(super) u64);

impl Sequence {
    pub(super) fn word(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn signed(&mut self) -> i128 {
        ((self.word() as i128) << 64) | self.word() as i128
    }
}

#[test]
fn three_storage_classes_survive_mixed_commits_aborts_and_aliases() {
    let mut rng = Sequence(0x4ccc_d0ea_e482_971c);
    let p = Pair::new("state");
    let mut state: (Option<u32>, Option<u32>, Option<u32>) = (None, None, None);
    for _ in 0..512 {
        let n = rng.word() as u32 % 1000;
        match rng.word() % 10 {
            0 => {
                p.returns("store", (n,), ());
                state = (Some(n), Some(n + 1), Some(n + 2));
            }
            1 => {
                p.returns("clear", (), ());
                state = (None, None, None);
            }
            2 => {
                assert_eq!(
                    p.compare("attempt", (false,)),
                    Err(Error::from_contract_error(4))
                );
            }
            3 => {
                p.returns("attempt", (true,), 15u32);
                state = (Some(11), Some(13), Some(15));
            }
            4 => p.rejects("store", (u32::MAX - 1,)),
            5 => {
                p.returns("alias", (symbol_short!("SCORE"), n), Some(n));
                state.1 = Some(n);
            }
            6 => p.returns("alias", (symbol_short!("OTHER"), n), state.1),
            7 => p.returns(
                "present",
                (),
                (state.0.is_some(), state.1.is_some(), state.2.is_some()),
            ),
            8 if state.2.is_some() => p.returns("keep", (), ()),
            _ => {
                let x = state.0.unwrap_or_default() + 1;
                let y = state.1.unwrap_or_default() + 2;
                let z = state.2.unwrap_or_default() + 3;
                p.returns("bump", (), (x, y, z));
                state = (Some(x), Some(y), Some(z));
            }
        }
        p.returns("values", (), state);
    }
}

#[test]
fn signed_multi_limb_quotients_match_rust_for_mixed_operand_widths() {
    let mut rng = Sequence(0xdda6_1f81_60eb_32ff);
    let p = Pair::new("arithmetic");
    for _ in 0..1536 {
        let a = rng.signed();
        let b = rng.signed() >> (rng.word() % 128);
        p.returns(
            "checked",
            (a, b),
            (
                a.checked_add(b),
                a.checked_sub(b),
                a.checked_mul(b),
                a.checked_div(b),
            ),
        );
        p.returns("rem128", (a, b), a.checked_rem(b));
    }
}

#[test]
fn products_and_carries_cross_the_host_object_boundary() {
    let mut rng = Sequence(0x0ae6_32b9_507a_0612);
    let p = Pair::new("limits");
    for _ in 0..1024 {
        let a = rng.signed() as u128 >> (rng.word() % 128);
        let b = rng.signed() as u128 >> (rng.word() % 128);
        p.returns(
            "wraps",
            (a, b),
            (a.wrapping_add(b), a.wrapping_sub(b), a.wrapping_mul(b)),
        );
        let x = a as i64;
        let y = b as i64;
        p.returns(
            "clamp",
            (x, y),
            (
                x.saturating_add(y),
                x.saturating_sub(y),
                x.saturating_mul(y),
            ),
        );
    }
}

#[test]
fn signed_multiplication_checks_cross_products_and_the_final_carry() {
    let mut rng = Sequence(0x73b1_0e2d_0bd9_0875);
    let p = Pair::new("amounts");
    for _ in 0..2048 {
        let a = rng.signed() >> (rng.word() % 128);
        let b = rng.signed() >> (rng.word() % 128);
        p.returns(
            "scale",
            (a, b),
            (a.checked_mul(b), a.wrapping_mul(b), a.saturating_mul(b)),
        );
    }
}

#[test]
fn power_keeps_the_high_bit_of_each_generated_exponent() {
    let mut rng = Sequence(0xe3ba_9ddc_19ab_cd2f);
    let p = Pair::new("amounts");
    for _ in 0..512 {
        let a = rng.signed();
        let by = (rng.word() as u32) | (1 << 31);
        p.returns("compound", (a, by), (a.checked_pow(by), a.wrapping_pow(by)));
    }
}
