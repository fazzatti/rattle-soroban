use super::Pair;
use soroban_sdk::{
    testutils::{Address as _, MuxedAddress as _},
    Address, MuxedAddress, String,
};

const ZERO: &str = "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF";

#[test]
fn normalized_errors_keep_the_original_payload_or_report_a_type_mismatch() {
    use soroban_sdk::{
        xdr::{ScErrorCode, ScErrorType},
        Error, Val,
    };
    let p = Pair::new("routing");
    let wrong = Error::from_type_and_code(ScErrorType::Value, ScErrorCode::UnexpectedType);
    for input in [
        Error::from_contract_error(0),
        Error::from_contract_error(u32::MAX),
        Error::from_type_and_code(ScErrorType::Storage, ScErrorCode::MissingValue),
    ] {
        p.returns(
            "normalize",
            (input.to_val(),),
            (true, input.to_val(), wrong),
        );
    }
    for other in [Val::VOID.to_val(), Val::from(u32::MAX), Val::from(false)] {
        p.returns("normalize", (other,), (false, wrong.to_val(), wrong));
    }
}

#[test]
fn borrowed_numeric_snapshots_work_for_immediate_and_object_words() {
    use soroban_sdk::{Duration, Timepoint, I256, U256};
    let p = Pair::new("routing");
    let env = p.env();
    for args in [
        (
            Timepoint::from_unix(env, 9),
            Duration::from_seconds(env, 12),
            I256::from_i32(env, -7),
            U256::from_u32(env, 11),
        ),
        (
            Timepoint::from_unix(env, u64::MAX),
            Duration::from_seconds(env, u64::MAX),
            I256::min_value(env),
            U256::max_value(env),
        ),
    ] {
        p.returns("snapshot", args.clone(), args);
    }
}

#[test]
fn parses_a_literal_account_into_both_address_types() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    p.returns("constant", (), (a.clone(), a));
}

#[test]
fn account_and_contract_strkeys_round_trip_from_text_and_bytes() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    p.returns("parse", (a.to_string(),), (a.clone(), a));
    let c = p.rust.address.clone();
    p.returns("parse", (c.to_string(),), (c.clone(), c));
}

#[test]
fn rejects_invalid_strkeys() {
    let p = Pair::new("routing");
    p.rejects("parse", (String::from_str(p.env(), "nope"),));
}

#[test]
fn ordinary_address_parser_rejects_a_muxed_strkey() {
    let p = Pair::new("routing");
    let dest = MuxedAddress::new(Address::from_str(p.env(), ZERO), 9);
    p.rejects("parse", (dest.to_strkey(),));
}

#[test]
fn multiplexed_strkeys_round_trip_account_and_contract_identifiers() {
    let p = Pair::new("routing");
    let to = MuxedAddress::new(Address::from_str(p.env(), ZERO), 7);
    p.returns("route", (to.to_strkey(),), (to.clone(), to));
    let to = MuxedAddress::new(&p.rust.address, u64::MAX);
    p.returns("route", (to.to_strkey(),), (to.clone(), to));
}

#[test]
fn value_views_and_contract_address_use_the_calling_environment() {
    let p = Pair::new("routing");
    let a = Address::generate(p.env());
    p.returns(
        "address",
        (a.clone(),),
        (a.to_string(), a.clone(), a, p.rust.address.clone()),
    );
}

#[test]
fn plain_destination_has_no_multiplexing_identifier() {
    let p = Pair::new("routing");
    let a = p.rust.address.clone();
    p.returns(
        "inspect",
        (a.clone(),),
        (a.clone(), None::<u64>, a.to_string(), a.clone(), a, 100u32),
    );
}

#[test]
fn zero_identifier_is_distinct_from_a_plain_destination() {
    let p = Pair::new("routing");
    let a = Address::from_str(p.env(), ZERO);
    let to = MuxedAddress::new(&a, 0);
    p.returns(
        "inspect",
        (to.clone(),),
        (a, Some(0u64), to.to_strkey(), to.clone(), to, 100u32),
    );
}

#[test]
fn maximum_identifier_survives_muxed_contract_conversion() {
    let p = Pair::new("routing");
    let a = p.rust.address.clone();
    let to = MuxedAddress::new(&a, u64::MAX);
    p.returns(
        "inspect",
        (to.clone(),),
        (a, Some(u64::MAX), to.to_strkey(), to.clone(), to, 100u32),
    );
}

#[test]
fn conversions_distinguish_ordinary_addresses_from_zero_and_maximal_muxed_ids() {
    let p = Pair::new("routing");
    for base in [Address::from_str(p.env(), ZERO), p.rust.address.clone()] {
        for id in [None, Some(0), Some(u64::MAX)] {
            let to = match id {
                Some(n) => MuxedAddress::new(&base, n),
                None => MuxedAddress::from(&base),
            };
            p.returns(
                "destinations",
                (base.clone(), to.clone()),
                (base.clone(), base.clone(), to, None::<u64>, id),
            );
        }
    }
}

#[test]
fn owned_handles_keep_their_raw_object_types_and_unread_items() {
    use soroban_sdk::{map, vec, Bytes, BytesN, Symbol};
    let p = Pair::new("routing");
    let e = p.env();
    let fixed = BytesN::from_array(e, &[0, 128, 250, 255]);
    let text = String::from_str(e, "été");
    let map = map![e, (Symbol::new(e, "amount"), 3u32)];
    // The declared Vec<BytesN<4>> may still contain an uninspected short item.
    let values = vec![e, fixed.to_bytes(), Bytes::from_slice(e, &[7, 8])];
    p.returns(
        "handles",
        (values.clone(), map.clone(), fixed.clone(), text.clone()),
        (values, map, fixed.to_bytes(), fixed, text, 4u32),
    );
}

#[test]
fn lazy_retyping_observes_only_the_item_requested() {
    use soroban_sdk::{map, vec, IntoVal, Symbol, Val, Vec};
    let p = Pair::new("routing");
    let e = p.env();
    let map = map![e, (Symbol::new(e, "old"), false)];
    let good: Val = 7u32.into_val(e);
    let bad: Val = 7i32.into_val(e);
    for (raw, valid) in [
        (Vec::<Val>::new(e), true),
        (vec![e, good, bad], true),
        (vec![e, bad, good], false),
        (vec![e, Val::VOID.to_val()], false),
    ] {
        p.returns(
            "lazy",
            (raw.clone(), map.clone()),
            (raw, map.clone(), valid),
        );
    }
}

#[test]
fn only_registered_addresses_have_executable_information() {
    let p = Pair::new("routing");
    p.returns("present", (p.rust.address.clone(),), (true, true));
    p.returns("present", (Address::generate(p.env()),), (false, false));
    p.returns(
        "present",
        (Address::from_str(p.env(), ZERO),),
        (false, false),
    );
}

#[test]
fn deployment_types_and_qualified_auth_contexts_preserve_their_sdk_layouts() {
    use soroban_sdk::{
        auth::ContractContext, BytesN, ContractExecutable, ContractExecutableRef, Symbol, Vec,
    };
    let p = Pair::new("routing");
    let owner = Address::generate(p.env());
    let code = ContractExecutable::Wasm(BytesN::from_array(p.env(), &[19; 32]));
    p.returns("code_owner", (code,), None::<Address>);
    let code = ContractExecutable::ExternalRef(ContractExecutableRef {
        owner: owner.clone(),
        tag: String::from_str(p.env(), "stable"),
    });
    p.returns("code_owner", (code,), Some(owner.clone()));
    let fn_name = Symbol::new(p.env(), "transfer");
    let context = ContractContext {
        contract: owner,
        fn_name: fn_name.clone(),
        args: Vec::new(p.env()),
    };
    p.returns("selector", (context,), fn_name);
}

#[test]
fn deployed_code_and_category_follow_the_sdk_address_union() {
    use soroban_sdk::{BytesN, Executable};
    let p = Pair::new("routing");
    // Register identical code on both ledgers, since the two caller
    // artifacts themselves have different Wasm hashes.
    let endpoint = super::cross::target(&p, "arithmetic");
    let code = endpoint.executable();
    assert!(matches!(code, Some(Executable::Wasm(_))));
    p.returns("deployed", (endpoint,), code);
    p.returns(
        "deployed",
        (Address::generate(p.env()),),
        None::<Executable>,
    );
    for (code, kind) in [
        (
            Executable::Wasm(BytesN::from_array(p.env(), &[17; 32])),
            1u32,
        ),
        (Executable::StellarAsset, 2),
        (Executable::Account, 3),
    ] {
        p.returns("category", (code,), kind);
    }
}

#[test]
fn equal_content_keeps_the_selected_bytes_handle_and_reversed_bounds_trap() {
    use soroban_sdk::Bytes;
    let p = Pair::new("routing");
    let b = |v| Bytes::from_slice(p.env(), &[v]);
    for (x, low, high) in [
        (2, 2, 2),
        (2, 2, 4),
        (2, 0, 2),
        (2, 1, 3),
        (9, 1, 3),
        (0, 1, 3),
    ] {
        p.returns(
            "limit",
            (b(x), b(low), b(high)),
            (b(x.clamp(low, high)), (low..=high).contains(&x), true, true),
        );
    }
    p.rejects("limit", (b(2), b(4), b(1)));
}
