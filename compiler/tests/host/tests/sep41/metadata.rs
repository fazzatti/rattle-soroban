//! A projection still has to decode the entire SDK contracttype.
use super::{
    Bytes, Error, IntoVal, Map, Pair, ScErrorCode, ScErrorType, ScVal, String, Symbol, TryFromVal,
    Val,
};

const GETTERS: [&str; 3] = ["decimals", "name", "symbol"];

#[track_caller]
fn check(p: &Pair, case: &str, stored: Option<Val>, expected: Result<[Val; 3], Error>) {
    let e = &p.cpu.env;
    let wire = stored.map(|v| ScVal::try_from_val(e, &v).unwrap());
    for host in [&p.cpu, &p.memory] {
        let env = &host.env;
        env.as_contract(&host.id, || {
            let key = (Symbol::new(env, "Meta"),);
            let storage = env.storage().instance();
            match &wire {
                Some(v) => storage.set(&key, &Val::try_from_val(env, v).unwrap()),
                None => storage.remove(&key),
            }
        });
    }
    let cpu = e.to_ledger_snapshot();
    let memory = p.memory.env.to_ledger_snapshot();
    for (i, method) in GETTERS.into_iter().enumerate() {
        let result = expected.map(|values| ScVal::try_from_val(e, &values[i]).unwrap());
        assert_eq!(p.call(method, ()), result, "{case}: {method}");
        assert_eq!(e.to_ledger_snapshot(), cpu, "{case}: CPU mode {method}");
        assert_eq!(
            p.memory.env.to_ledger_snapshot(),
            memory,
            "{case}: memory mode {method}"
        );
    }
}

pub(super) fn projections(p: Pair) {
    let e = &p.cpu.env;
    let values: [Val; 3] = [
        u32::MAX.into_val(e),
        String::from_str(e, "Unidades de teste 🪙").into_val(e),
        String::from_str(e, "TÉ").into_val(e),
    ];
    let mut data = Map::<Val, Val>::new(e);
    for (field, value) in GETTERS.into_iter().zip(values) {
        data.set(Symbol::new(e, field).into_val(e), value);
    }
    check(
        &p,
        "absent Meta",
        None,
        Err(Error::from_contract_error(105)),
    );
    check(
        &p,
        "replacement",
        Some(data.clone().into_val(e)),
        Ok(values),
    );

    // A present value must pass sparse unpacking and every field conversion.
    // Host try_call exposes recoverable conversion traps as Context/InvalidAction.
    let invalid = Err(Error::from_type_and_code(
        ScErrorType::Context,
        ScErrorCode::InvalidAction,
    ));
    check(&p, "stored Void", Some(Val::VOID.to_val()), invalid);
    let wrong: [Val; 3] = [
        7i32.into_val(e),
        Symbol::new(e, "Token").into_val(e),
        Bytes::from_slice(e, b"TST").into_val(e),
    ];
    for (field, value) in GETTERS.into_iter().zip(wrong) {
        let mut row = data.clone();
        let key = Symbol::new(e, field).into_val(e);
        assert_eq!(row.remove(key), Some(()));
        check(
            &p,
            &format!("missing {field}"),
            Some(row.clone().into_val(e)),
            invalid,
        );
        row.set(key, value);
        check(
            &p,
            &format!("wrong {field}"),
            Some(row.into_val(e)),
            invalid,
        );
    }

    // Unknown symbols can sort before, between and after requested fields.
    // Non-symbols are rejected even in the tail after the last requested key.
    for extra in ["added", "issuer", "notes", "version"] {
        data.set(Symbol::new(e, extra).into_val(e), 17u32.into_val(e));
    }
    check(
        &p,
        "extra symbols",
        Some(data.clone().into_val(e)),
        Ok(values),
    );
    for (case, key) in [
        ("numeric key", 1u32.into_val(e)),
        ("address key", p.cpu.owner.clone().into_val(e)),
    ] {
        let mut row = data.clone();
        row.set(key, 1u32.into_val(e));
        check(&p, case, Some(row.into_val(e)), invalid);
    }
}
