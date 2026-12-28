//! Wire boundaries that exceed the fixed issuance. Seed only the starting
//! balances. Every transfer, approval, debit and read runs the deployed Wasms.
use super::{
    Address, Grant, IntoVal, MuxedAddress, Pair, Routed, ScAddress, ScVal, Symbol, TryFromVal,
    Units, Val,
};
use soroban_sdk::{
    testutils::MuxedAddress as _,
    xdr::{AccountId, PublicKey, Uint256},
};

const FIRST_BOXED: i128 = 1 << 55;
const WIDE: i128 = (1 << 108) - 0x0102_0304_0506_0708;

fn seed(p: &Pair, owner: i128, spender: Option<i128>) {
    for host in [&p.rust, &p.rattle] {
        let e = &host.env;
        e.as_contract(&host.id, || {
            let store = e.storage().persistent();
            let key = Symbol::new(e, "Balance");
            store.set(&(&key, &host.owner), &owner);
            if let Some(n) = spender {
                store.set(&(&key, &host.spender), &n);
            }
        });
    }
}

pub(super) fn routes(p: Pair) {
    let owner = &p.rust.owner;
    let e = &p.rust.env;
    let account = ScAddress::Account(AccountId(PublicKey::PublicKeyTypeEd25519(Uint256(
        *b"abcdefghijklmnopqrstuvwxyz012345",
    ))));
    let account = Address::try_from_val(e, &account).unwrap();
    seed(&p, i128::MAX, None);
    // Debit to zero, then rebuild the largest positive value at the same key.
    p.expect("transfer", (owner, owner, i128::MAX), ());
    p.event("transfer", &[owner, owner], i128::MAX);
    p.expect("balance", (owner,), i128::MAX);
    let mut remaining = i128::MAX;
    for dest in [&account, &p.rust.id] {
        let mut credited = 0i128;
        p.expect("transfer", (owner, dest, FIRST_BOXED - 1), ());
        p.event("transfer", &[owner, dest], FIRST_BOXED - 1);
        remaining -= FIRST_BOXED - 1;
        credited += FIRST_BOXED - 1;
        p.expect("balance", (dest,), credited);
        for (id, amount) in [
            (0, FIRST_BOXED),
            (u64::MAX, FIRST_BOXED + 1),
            (0x0102_0304_0506_0708, WIDE),
        ] {
            let recipient = MuxedAddress::new(dest, id);
            match (ScAddress::from(dest), ScVal::from(&recipient)) {
                (ScAddress::Account(_), ScVal::Address(ScAddress::MuxedAccount(a))) => {
                    assert_eq!(a.id, id)
                }
                (ScAddress::Contract(_), ScVal::Address(ScAddress::MuxedContract(c))) => {
                    assert_eq!(c.id, id)
                }
                _ => panic!("wrong muxed address representation"),
            }
            p.expect("transfer", (owner, recipient, amount), ());
            p.event(
                "transfer",
                &[owner, dest],
                Routed {
                    amount,
                    to_muxed_id: Some(id),
                },
            );
            credited += amount;
            remaining -= amount;
            // The ID belongs in the event, never in a separate balance key.
            p.expect("balance", (dest,), credited);
            p.expect("balance", (owner,), remaining);
        }
    }
}

pub(super) fn spending(p: Pair) {
    let owner = &p.rust.owner;
    let op = &p.rust.spender;
    let start = WIDE * 2 + FIRST_BOXED - 1;
    let credit = i128::MAX - WIDE + 1;
    let quota = start + 1;
    seed(&p, start, Some(credit));
    p.expect("approve", (owner, op, quota, 1_100u32), ());
    p.event(
        "approve",
        &[owner, op],
        Grant {
            amount: quota,
            live_until_ledger: 1_100,
        },
    );
    for n in [
        -FIRST_BOXED + 1,
        -FIRST_BOXED,
        -FIRST_BOXED - 1,
        -WIDE,
        i128::MIN,
    ] {
        let value: Val = n.into_val(&p.rust.env);
        assert_eq!(value.is_object(), n < -FIRST_BOXED);
        p.reject("approve", (owner, op, n, 1_100u32), 103);
        p.reject("burn_from", (op, owner, n), 103);
    }
    // First failure follows a grant write. The second also follows a debit
    // and balance TTL renewals, failing only when the credit exceeds MAX.
    p.reject("burn_from", (op, owner, quota), 100);
    p.reject("transfer_from", (op, owner, op, WIDE), 104);
    p.grant(Some((quota, 1_100, 1_000)));
    p.balance_ttl(19_999);
    p.expect("balance", (owner,), start);
    p.expect("balance", (op,), credit);

    // One unit less succeeds at MAX. Spend across both the 64-bit limb
    // boundary and the small/boxed boundary in two independent records.
    p.expect("transfer_from", (op, owner, op, WIDE - 1), ());
    p.event("transfer", &[owner, op], WIDE - 1);
    p.expect("balance", (op,), i128::MAX);
    let mut remaining = WIDE + FIRST_BOXED;
    for n in [WIDE, 1, FIRST_BOXED - 1] {
        p.expect("burn_from", (op, owner, n), ());
        p.event("burn", &[owner], Units { amount: n });
        remaining -= n;
        p.grant(Some((remaining + 1, 1_100, 1_000)));
        p.expect("allowance", (owner, op), remaining + 1);
        p.expect("balance", (owner,), remaining);
    }
    p.balance_ttl(518_400);
}
