use rattle_soroban::compile_unverified;
use soroban_sdk::{testutils::EnvTestConfig, vec, Env, Error, Symbol};

fn arithmetic() -> (Env, soroban_sdk::Address) {
    let e = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let wasm = compile_unverified(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn credit(a:i128,b:i128)->i128 { a+b }
#[contract] pub fn debit(a:i128,b:i128)->i128 { a-b }
#[contract] pub fn ratio(a:i128,b:i128,c:i128)->i128 {
    ((a as I256 * b as I256) / c as I256) as i128
}
#[contract] pub fn negative(x:i128)->bool {x<0}
#[contract] pub fn max()->u128 {u128::MAX}
#[contract] pub fn min()->i128 {i128::MIN}
#[contract] pub fn time(n:Timepoint)->u64 {n.as_secs()}
#[contract] pub fn step(n:u64)->u64 {n+1}
#[contract] pub fn smaller(a:i32,b:i32)->bool {a<b}
#[contract] pub fn price(n:u64)->u32 {n as u32}"#,
    )
    .unwrap()
    .wasm;
    let id = e.register(wasm.as_slice(), ());
    (e, id)
}

#[test]
fn small_signed_sum_can_be_negative() {
    let (e, id) = arithmetic();
    let args = vec![&e, (-7_i128).into_val(&e), 2_i128.into_val(&e)];
    assert_eq!(
        e.invoke_contract::<i128>(&id, &Symbol::new(&e, "credit"), args),
        -5
    );
}

use soroban_sdk::IntoVal;

#[test]
fn wide_signed_object_preserves_every_bit() {
    let (e, id) = arithmetic();
    let args = vec![&e, i128::MAX.into_val(&e), 1_i128.into_val(&e)];
    assert_eq!(
        e.invoke_contract::<i128>(&id, &Symbol::new(&e, "debit"), args),
        i128::MAX - 1
    );
}

#[test]
fn wide_intermediate_avoids_losing_share_precision() {
    let (e, id) = arithmetic();
    let args = vec![
        &e,
        i128::MAX.into_val(&e),
        5_i128.into_val(&e),
        10_i128.into_val(&e),
    ];
    assert_eq!(
        e.invoke_contract::<i128>(&id, &Symbol::new(&e, "ratio"), args),
        i128::MAX / 2
    );
}

#[test]
fn overflowing_i128_is_rejected() {
    let (e, id) = arithmetic();
    let args = vec![&e, i128::MAX.into_val(&e), 1_i128.into_val(&e)];
    assert!(e
        .try_invoke_contract::<i128, Error>(&id, &Symbol::new(&e, "credit"), args)
        .is_err());
}

#[test]
fn signed_constants_cover_the_minimum() {
    let (e, id) = arithmetic();
    assert_eq!(
        e.invoke_contract::<i128>(&id, &Symbol::new(&e, "min"), vec![&e]),
        i128::MIN
    );
}

#[test]
fn unsigned_constants_cover_the_maximum() {
    let (e, id) = arithmetic();
    assert_eq!(
        e.invoke_contract::<u128>(&id, &Symbol::new(&e, "max"), vec![&e]),
        u128::MAX
    );
}

#[test]
fn primitive_cast_truncates_to_the_destination_width() {
    let (e, id) = arithmetic();
    let args = vec![&e, (1u64 << 32).into_val(&e)];
    assert_eq!(
        e.invoke_contract::<u32>(&id, &Symbol::new(&e, "price"), args),
        0
    );
}

#[test]
fn compare_object_to_small_signed_zero() {
    let (e, id) = arithmetic();
    let args = vec![&e, i128::MIN.into_val(&e)];
    assert!(e.invoke_contract::<bool>(&id, &Symbol::new(&e, "negative"), args));
}

#[test]
fn small_signed_comparison_observes_sign() {
    let (e, id) = arithmetic();
    let args = vec![&e, (-3i32).into_val(&e), 1i32.into_val(&e)];
    assert!(e.invoke_contract::<bool>(&id, &Symbol::new(&e, "smaller"), args));
}
