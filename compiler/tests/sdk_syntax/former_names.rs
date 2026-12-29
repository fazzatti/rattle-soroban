//! These deprecated aliases are still public in SDK 30.1.0 guest code.
//! Resolve the owner before shortening an import, even for the two Fr types.
use crate::{compile_unverified, contract, error, model};

fn guest(body: &str) -> Vec<u8> {
    compile_unverified(&contract(body)).unwrap().wasm
}

#[test]
fn data_points_to_the_same_storage_and_preserves_the_key() {
    let canonical = r#"use soroban_sdk::storage::Storage;
        #[contractimpl] impl Test {
            pub fn read(e:Env,k:u32)->bool reads { persistent[k] } {
                let s:Storage=e.storage();
                Storage::persistent(&s).has(&k)
            }
        }"#;
    let expected = guest(canonical);
    for (import, id) in [
        ("use soroban_sdk::data::Data;", "Data"),
        ("use soroban_sdk::data::Data as Old;", "Old"),
        ("use soroban_sdk::data::*;", "Data"),
        ("use soroban_sdk::data as old;", "old::Data"),
        ("", "soroban_sdk::data::Data"),
    ] {
        let source = canonical
            .replace("use soroban_sdk::storage::Storage;", import)
            .replace("Storage", id);
        assert_eq!(guest(&source), expected, "{id}");
        model(&source);
    }
}

#[test]
fn older_token_trait_still_requires_all_methods_and_the_same_signatures() {
    let source = include_str!("../../../examples/credits/credits.rt");
    let expected = compile_unverified(source).unwrap().wasm;
    for (import, name) in [
        ("token::Interface", "Interface"),
        ("token::Interface as LedgerToken", "LedgerToken"),
        ("token::*", "Interface"),
        ("token", "token::Interface"),
    ] {
        let alias = source
            .replace("token::TokenInterface", import)
            .replace("impl TokenInterface for", &format!("impl {name} for"));
        assert_ne!(source, alias);
        assert_eq!(compile_unverified(&alias).unwrap().wasm, expected);
    }
    let incomplete = "#[contractimpl] impl token::Interface for Test {}";
    assert!(error(incomplete).contains("missing required"));
}

#[test]
fn older_wrappers_keep_their_wire_shape_and_service_identity() {
    for (alias, name) in [
        ("bls12_381::G1Affine", "Bls12381G1Affine"),
        ("bls12_381::G2Affine", "Bls12381G2Affine"),
        ("bls12_381::Fp", "Bls12381Fp"),
        ("bls12_381::Fp2", "Bls12381Fp2"),
        ("bls12_381::Fr", "Bls12381Fr"),
        ("bn254::Fr", "Bn254Fr"),
        ("BnScalar", "Bn254Fr"),
    ] {
        let body = "#[contractimpl] impl Test {pub fn echo(x:Old)->Old{x}}";
        let expected = guest(&body.replace("Old", name));
        let id = format!("soroban_sdk::crypto::{alias}");
        assert_eq!(guest(&body.replace("Old", &id)), expected);
        assert_eq!(guest(&format!("use {id} as Old; {body}")), expected);
    }
    let both = r#"use soroban_sdk::crypto::{bls12_381::Fr as Left, bn254::Fr as Right};
        #[contractimpl] impl Test {pub fn echo(x:Left)->Right{x}}"#;
    assert!(error(both).contains("Bn254Fr"));
    let ambiguous = r#"use soroban_sdk::crypto::{bls12_381::*, bn254::*};
        #[contractimpl] impl Test {pub fn echo(x:Fr)->Fr{x}}"#;
    assert!(error(ambiguous).contains("ambiguous glob"));
}

#[test]
fn former_names_do_not_create_new_paths() {
    for spelling in [
        "Interface",
        "Data",
        "Storage",
        "data::Persistent",
        "storage::Data",
        "token::Data",
        "crypto::G1Affine",
        "crypto::bls12_381::BnScalar",
        "crypto::bn254::Fp",
    ] {
        let source =
            format!("use soroban_sdk::{spelling}; #[contractimpl] impl Test {{pub fn go(){{}}}}");
        assert!(error(&source).contains("supported SDK"), "{spelling}");
    }
    let local = r#"
        #[contracttype]pub struct Data {pub key:u32}
        #[contractimpl] impl Test {pub fn read(x:Data)->u32 {x.key}}"#;
    assert_eq!(
        guest(local),
        guest(&format!("use soroban_sdk::data::*; {local}"))
    );
}

// The explicit Rattle dialect also accepts the two built-in token traits
// without a wildcard import. A qualified SDK path must give the same ABI.
#[test]
fn token_trait_paths_work_with_and_without_the_sdk_glob() {
    for (src, name, import) in [
        (
            include_str!("../../../examples/credits/credits.rt"),
            "TokenInterface",
            "token::TokenInterface, ",
        ),
        (
            include_str!("../parity/asset/contract.rt"),
            "StellarAssetInterface",
            ", StellarAssetInterface",
        ),
    ] {
        let expected = compile_unverified(src).unwrap().wasm;
        let stripped = src.replace(import, "");
        assert_ne!(stripped, src);
        let head = format!("impl {name} for");
        for (module, extra) in [
            ("token", ""),
            ("soroban_sdk::token", ""),
            ("api", "use soroban_sdk::token as api;"),
        ] {
            let alt = stripped
                .replace(&head, &format!("impl {module}::{name} for"))
                .replace(
                    "use soroban_sdk::{",
                    &format!("{extra} use soroban_sdk::{{"),
                );
            assert_ne!(alt, stripped);
            assert_eq!(
                compile_unverified(&alt).unwrap().wasm,
                expected,
                "{module}::{name}"
            );
        }
        for invalid in [format!("unrelated::{name}"), "token::NotAnInterface".into()] {
            let alt = stripped.replace(&head, &format!("impl {invalid} for"));
            let message = compile_unverified(&alt)
                .err()
                .expect("unrecognized trait path");
            assert!(
                message.contains("expected a local contract or trait"),
                "{message}"
            );
        }
    }
}
