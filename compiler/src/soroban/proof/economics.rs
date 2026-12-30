//! Independent consequences of the checked one-step rules. Use unbounded
//! arithmetic here. The per-method proof checks every fixed-width operation
//! and the actual order of debits, credits and conversions separately.
use super::*;

// With positive adjusted reserves the price equations checked in the
// guest imply both sides of each rounding interval. The remainder is
// measured in denominator units. This excludes a one-unit overpayment.
pub(super) fn price() -> Bool {
    let product = Int::new_const("product");
    let d = Int::new_const("denominator");
    let floor = product.div(&d);
    let ceil = (&product + &d - 1i64).div(&d);
    let exact = product.modulo(&d).eq(0);
    let bounds = all(&[
        (&floor * &d).le(&product),
        product.lt((&floor + 1i64) * &d),
        ((&ceil - 1i64) * &d).lt(&product),
        product.le(&ceil * &d),
        exact.implies(ceil.eq(&floor)),
        exact.not().implies(ceil.eq(&floor + 1i64)),
    ]);
    all(&[product.ge(0), d.gt(0), bounds.not()])
}

// Let k range over all addresses, including an already visited recipient.
// Apply the three local balance postconditions and the closed key frame
// to an arbitrary previous prefix. The empty prefix adds zero. No sum is
// evaluated by the guest, so cumulative volume may exceed i128::MAX.
pub(super) fn prefix() -> Bool {
    let k = Int::new_const("observer");
    let owner = Int::new_const("owner");
    let recipient = Int::new_const("recipient");
    let n = Int::new_const("amount");
    let entry = Int::new_const("entry_balance");
    let delta = Int::new_const("prior_net_change");
    let before = &entry + &delta;
    let after = Int::new_const("next_balance");
    let sender = k.eq(&owner);
    let receiver = k.eq(&recipient);
    let different = owner.ne(&recipient);
    let local = all(&[
        all(&[sender.clone(), different.clone()]).implies(after.eq(&before - &n)),
        all(&[receiver.clone(), different.clone()]).implies(after.eq(&before + &n)),
        all(&[sender.clone(), different.not()]).implies(after.eq(&before)),
        all(&[receiver.not(), sender.not()]).implies(after.eq(&before)),
    ]);
    let zero = Int::from(0);
    let next = delta - sender.ite(&n, &zero) + receiver.ite(&n, &zero);
    all(&[local, after.ne(entry + next)])
}
