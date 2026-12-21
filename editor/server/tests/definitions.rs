//! Locations are supplied by the editor that serves the virtual Rust files.
//! Bare language server clients still have file-local navigation.
mod support;
use rattle_soroban_lsp::Server;
use serde_json::json;
use support::*;

fn indexed() -> Server {
    let mut server = Server::default();
    let locations = [
        "Env",
        "Address",
        "Env.storage",
        "Instance.get",
        "Hash",
        "Context.Contract",
        "ContractContext.contract",
        "TokenClient",
        "TokenClient.balance",
        "StellarAssetClient.mint",
        "IntoVal.into_val",
        "ToXdr.to_xdr",
        "UnwrapOptimized.unwrap_optimized",
        "contractevent",
        "symbol_short",
        "auth",
        "ContractExecutable",
    ]
    .into_iter()
    .map(|key| {
        (
            key.to_owned(),
            json!({
                "uri":format!("rattle-sdk:/{key}.rs"),
                "range":{"start":{"line":2,"character":1},"end":{"line":2,"character":5}}
            }),
        )
    })
    .collect::<serde_json::Map<_, _>>();
    request(
        &mut server,
        "initialize",
        json!({"capabilities":{},"initializationOptions":{"sdkLocations":locations}}),
    );
    notify(&mut server, "initialized", json!({}));
    server
}

#[test]
fn an_sdk_type_has_a_rust_definition_in_the_opted_in_client() {
    let answer = cursor(&mut indexed(), "fn f(e:E|nv){}", "textDocument/definition");
    assert_eq!(answer["uri"], "rattle-sdk:/Env.rs");
    assert_eq!(answer["range"]["start"], json!({"line":2,"character":1}));
}

#[test]
fn a_client_with_no_virtual_source_provider_gets_no_unopenable_links() {
    assert!(cursor(&mut ready(), "fn f(e:E|nv){}", "textDocument/definition").is_null());
}

#[test]
fn sdk_methods_resolve_from_local_receivers() {
    let answer = cursor(
        &mut indexed(),
        "fn f(e:Env){ let state=e.storage().instance(); state.ge|t(&K) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/Instance.get.rs");
}

#[test]
fn an_explicit_import_uses_the_sdk_even_with_a_local_homonym() {
    let answer = cursor(
        &mut indexed(),
        "struct Address; use soroban_sdk::{Ad|dress};",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/Address.rs");
}

#[test]
fn a_local_type_still_goes_to_its_own_declaration() {
    let answer = cursor(
        &mut indexed(),
        "struct Address;\nfn f(a: Ad|dress){}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], URI);
    assert_eq!(answer["range"]["start"]["line"], 0);
}

#[test]
fn qualified_definition_uses_the_correct_module() {
    let answer = cursor(
        &mut indexed(),
        "fn f(x: auth::ContractExe|cutable){}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/ContractExecutable.rs");
}

#[test]
fn contract_attribute_definition_opens_its_proc_macro() {
    let answer = cursor(
        &mut indexed(),
        "#[cont|ractevent] struct Paid{amount:u32}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/contractevent.rs");
}

#[test]
fn a_macro_in_an_expression_opens_its_definition() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){sym|bol_short!(\"OK\")}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/symbol_short.rs");
}

#[test]
fn a_derive_does_not_jump_to_the_crypto_type() {
    assert!(cursor(
        &mut indexed(),
        "#[derive(H|ash)] struct S;",
        "textDocument/definition"
    )
    .is_null());
}

#[test]
fn enum_payload_constructors_go_to_the_sdk_variant() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){Context::Con|tract(c)}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/Context.Contract.rs");
}

#[test]
fn record_field_initializers_use_the_record_source() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){ ContractContext { cont|ract: who } }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/ContractContext.contract.rs");
}

#[test]
fn a_generated_client_identifier_opens_its_local_trait() {
    let answer = cursor(
        &mut indexed(),
        r#"#[contractclient(name="PricesClient")] trait Prices{fn quote()->u32;}
    fn f(e:Env){ PricesCl|ient::new(&e,&id) }"#,
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], URI);
    assert_eq!(answer["range"]["start"]["line"], 0);
}

#[test]
fn generated_client_constructors_point_to_the_annotated_trait() {
    let answer = cursor(
        &mut indexed(),
        "#[contractclient] trait Prices{fn quote()->u32;}\nfn f(){ Prices::ne|w(&e,&id) }",
        "textDocument/definition",
    );
    assert_eq!(answer["range"]["start"]["line"], 0);
    assert_eq!(answer["uri"], URI);
}

#[test]
fn generated_try_methods_point_to_the_underlying_declaration() {
    let answer = cursor(
        &mut indexed(),
        "#[contractclient] trait Prices{\n fn quote()->u32;}\nfn f(c:Prices){ c.try_qu|ote() }",
        "textDocument/definition",
    );
    assert_eq!(answer["range"]["start"]["line"], 1);
    assert_eq!(answer["uri"], URI);
}

#[test]
fn a_token_client_path_goes_to_the_generated_type() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){ token::TokenCl|ient::new(&e,&a) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/TokenClient.rs");
}

#[test]
fn a_token_client_alias_resolves_the_canonical_client() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){ token::Clie|nt::new(&e,&a) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/TokenClient.rs");
}

#[test]
fn the_static_token_shorthand_resolves_a_standard_method() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){ token::bal|ance(asset,owner) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/TokenClient.balance.rs");
}

#[test]
fn administrative_token_calls_resolve_to_the_stellar_asset_interface() {
    let answer = cursor(
        &mut indexed(),
        "fn f(){ token::mi|nt(asset,owner,1) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/StellarAssetClient.mint.rs");
}

#[test]
fn a_conversion_opens_the_into_val_trait() {
    let answer = cursor(
        &mut indexed(),
        "fn f(a:Address){ a.into_|val(&e) }",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/IntoVal.into_val.rs");
}

#[test]
fn xdr_serialization_opens_the_trait_method() {
    let answer = cursor(
        &mut indexed(),
        "fn f(a:u32){a.to_xd|r(&e)}",
        "textDocument/definition",
    );
    assert_eq!(answer["uri"], "rattle-sdk:/ToXdr.to_xdr.rs");
}

#[test]
fn the_optimized_unwrap_points_to_the_sdk_trait() {
    let answer = cursor(
        &mut indexed(),
        "fn f(a:Option<Address>){a.unwrap_opt|imized()}",
        "textDocument/definition",
    );
    assert_eq!(
        answer["uri"],
        "rattle-sdk:/UnwrapOptimized.unwrap_optimized.rs"
    );
}

#[test]
fn unknown_receivers_do_not_jump_to_a_method_with_the_same_spelling() {
    assert!(cursor(
        &mut indexed(),
        "fn f(a:u32){a.stor|age()}",
        "textDocument/definition"
    )
    .is_null());
}
