//! Differential check against the exact SDK used by contractimport!.
use rattle_soroban::interface;
use soroban_sdk::xdr::{self, Limits, ReadXdr, ScSpecEntry as Entry, ScSpecTypeDef as D};
use soroban_spec::{
    names::{GENERATED_NAMES, RESERVED_NAMES},
    read::parse_raw,
    reduce::reduce,
};

#[path = "../../interfaces/market.rs"]
mod fixture;
use fixture::{market, record, rejected, wasm};

#[path = "qualified_names/desk.rs"]
mod desk;

#[test]
fn the_same_imported_contract_trait_runs_on_the_sdk_and_in_compiled_wasm() {
    use desk::{rates, Desk};
    use rattle_soroban::{compile_unverified, embed_contract_files};
    use soroban_sdk::{testutils::EnvTestConfig, Env};
    use std::path::Path;

    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let input = include_str!("qualified_names/desk.rs");
    let (source, _) = embed_contract_files(
        format!("#![no_std]\n{input}"),
        package.parent().unwrap(),
        package,
    )
    .unwrap();
    let compiled = compile_unverified(&source).unwrap();
    let env = Env::new_with_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    let sdk = env.register(Desk, ());
    let wasm = env.register(compiled.wasm.as_slice(), ());
    let expected = rates::Client::new(&env, &sdk);
    let actual = rates::Client::new(&env, &wasm);
    for n in [0u32, 16, 17, 18, u32::MAX] {
        assert_eq!(actual.quote(&n), expected.quote(&n));
        assert_eq!(actual.row(&n), expected.row(&n));
        assert_eq!(actual.cap(&n), expected.cap(&n));
    }
}

mod fiat {
    #[soroban_sdk::contracttype]
    pub struct Price {
        pub cents: u32,
    }
}

mod pool {
    #[soroban_sdk::contracttype]
    pub struct Price {
        pub units: i128,
    }
}

#[soroban_sdk::contracttype]
pub struct PricePair {
    pub ask: pool::Price,
    pub bid: fiat::Price,
}

fn compare(spec: &[Entry]) {
    let mut expected: Vec<_> = reduce(spec).unwrap().into_entries().collect();
    let output = interface(&wasm(spec), "Feed").unwrap();
    let mut actual = parse_raw(&output.spec).unwrap();
    expected.sort();
    actual.sort();
    assert_eq!(actual.len(), expected.len(), "{}", output.source);
    for (item, oracle) in actual.iter().zip(&expected) {
        assert_eq!(item, oracle);
    }
}

#[test]
fn the_sdk_crate_and_module_paths_determine_the_real_field_types() {
    let mut spec = vec![
        Entry::from_xdr(PricePair::spec_xdr(), Limits::none()).unwrap(),
        Entry::from_xdr(pool::Price::spec_xdr(), Limits::none()).unwrap(),
        Entry::from_xdr(fiat::Price::spec_xdr(), Limits::none()).unwrap(),
    ];
    assert_eq!(
        reduce(&spec)
            .unwrap()
            .renames()
            .filter(|r| r.collision())
            .count(),
        1
    );
    compare(&spec);
    spec.reverse();
    compare(&spec);
}

#[test]
fn generated_items_and_every_reserved_sdk_type_claim_their_name() {
    let mut spec = market();
    for name in RESERVED_NAMES.iter().chain(GENERATED_NAMES) {
        spec.push(record(&format!("::legacy::{name}"), "value", D::U32));
    }
    compare(&spec);
    spec.reverse();
    compare(&spec);
}

#[test]
fn ambiguous_paths_fail_for_both_importers() {
    for (spec, why) in rejected() {
        assert!(reduce(&spec).is_err(), "{spec:?}");
        assert!(interface(&wasm(&spec), "Feed").err().unwrap().contains(why));
    }
}
