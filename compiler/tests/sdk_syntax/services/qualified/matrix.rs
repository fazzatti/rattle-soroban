//! The pinned SDK catalogs are independent of the compiler's receiver
//! dispatch. Compare direct Wasm for the same typed call in both Rust
//! spellings. Paired guest execution and MIR witnesses remain separate.
use super::compare;
use std::collections::BTreeSet;

mod contracts;
mod services;

// The baseline includes seven deprecated receiver methods. The two
// generated client constructors are static functions and have no self.
const GROUPS: &[(&str, usize)] = &[
    ("Bls12_381", 23),
    ("Bn254", 11),
    ("Crypto", 11),
    ("CryptoHazmat", 5),
    ("CustomAccount", 2),
    ("Deployer", 13),
    ("DeployerWithAddress", 4),
    ("DeployerWithAsset", 2),
    ("Env", 14),
    ("Events", 2),
    ("ExecutableRefs", 6),
    ("Instance", 8),
    ("Ledger", 4),
    ("Logs", 2),
    ("Persistent", 8),
    ("Prng", 8),
    ("StellarAssetClient", 34),
    ("Storage", 4),
    ("Temporary", 7),
    ("TokenClient", 20),
];

const IMPORTS: &str = r#"
    use soroban_sdk::{
        auth::InvokerContractAuthEntry,
        crypto::{bls12_381::*,bn254::*,Crypto,CryptoHazmat},
        custom_account::CustomAccount,
        deploy::{Deployer,DeployerWithAddress,DeployerWithAsset},
        events::Events, executable_refs::ExecutableRefs,
        ledger::Ledger, logs::Logs, prng::Prng,
        storage::{Storage,Instance,Persistent,Temporary},
        token::{TokenClient,StellarAssetClient}
    };
"#;

#[derive(Default)]
struct Probe {
    parameters: String,
    setup: &'static str,
    generics: &'static str,
    arguments: &'static str,
    tail: &'static str,
    declaration: &'static str,
}

impl Probe {
    fn args(parameters: impl Into<String>, arguments: &'static str) -> Self {
        Self {
            parameters: parameters.into(),
            arguments,
            ..Self::default()
        }
    }

    fn typed(mut self, generics: &'static str) -> Self {
        self.generics = generics;
        self
    }

    fn then(mut self, tail: &'static str) -> Self {
        self.tail = tail;
        self
    }

    fn check(self, owner: &str, method: &str) -> Result<(), String> {
        let handle = match owner {
            "Bls12_381" => "e.crypto().bls12_381()",
            "Bn254" => "e.crypto().bn254()",
            "Crypto" => "e.crypto()",
            "CryptoHazmat" => "e.crypto_hazmat()",
            "CustomAccount" => "e.custom_account()",
            "Deployer" => "e.deployer()",
            "DeployerWithAddress" => "e.deployer().with_current_contract(salt)",
            "DeployerWithAsset" => "e.deployer().with_stellar_asset(asset)",
            "Env" => "e.clone()",
            "Events" => "e.events()",
            "ExecutableRefs" => "e.executable_refs()",
            "Instance" => "e.storage().instance()",
            "Ledger" => "e.ledger()",
            "Logs" => "e.logs()",
            "Persistent" => "e.storage().persistent()",
            "Prng" => "e.prng()",
            "Storage" => "e.storage()",
            "StellarAssetClient" => "StellarAssetClient::new(&e,&token)",
            "Temporary" => "e.storage().temporary()",
            "TokenClient" => "TokenClient::new(&e,&token)",
            _ => panic!("no handle for {owner}"),
        };
        let Self {
            parameters,
            setup,
            generics,
            arguments,
            tail,
            declaration,
        } = self;
        let source = |expr: &str| {
            format!(
                r#"
                {IMPORTS}
                {declaration}
                #[contractimpl] impl Test {{
                    pub fn probe(e: Env, {parameters}) {{
                        let service = {handle};
                        {setup}
                        let _ = {expr};
                    }}
                }}
            "#
            )
        };
        compare(
            source,
            &format!("service.{method}{generics}({arguments}){tail}"),
            &format!("{owner}::{method}{generics}(&service, {arguments}){tail}"),
            &format!("{owner}::{method}{generics}(&false, {arguments}){tail}"),
        )
    }
}

fn probe(owner: &str, method: &str) -> Probe {
    // The result of these handle-returning methods is used in the call,
    // so dropping an unevaluated accessor cannot pass the comparison.
    if method == "env" {
        return Probe::default().then(".ledger().sequence()");
    }
    match owner {
        "Bls12_381" | "Bn254" | "Crypto" | "CryptoHazmat" => services::opaque(owner, method),
        "CustomAccount"
        | "Deployer"
        | "DeployerWithAddress"
        | "DeployerWithAsset"
        | "StellarAssetClient"
        | "TokenClient" => contracts::invocation(owner, method),
        "Env" => environment(method),
        "Instance" | "Persistent" | "Temporary" => storage(owner, method),
        "Storage" => match method {
            "instance" | "persistent" | "temporary" => Probe::default().then(".has(&7u32)"),
            "max_ttl" => Probe::default(),
            _ => panic!("missing Storage::{method}"),
        },
        "ExecutableRefs" => match method {
            "has" | "get" => Probe::args("tag:String", "&tag"),
            "set" => Probe::args("tag:String, code:BytesN<32>", "&tag,&code"),
            "extend_ttl" => Probe::args("tag:String", "&tag,20,100"),
            "extend_ttl_with_limits" => Probe::args("tag:String", "&tag,100,10,90"),
            _ => panic!("missing ExecutableRefs::{method}"),
        },
        "Events" if method == "publish_event" => Probe {
            declaration:
                "#[contractevent] pub struct Changed { #[topic] pub id:u32, pub value:u32 }",
            ..Probe::args("id:u32,value:u32", "&Changed{id,value}")
        },
        "Events" if method == "publish" => Probe::args("id:u32,value:u32", "(id,),value"),
        "Ledger" => Probe::default(),
        "Logs" => Probe::args(
            "n:u32",
            r#""read", &[{e.storage().instance().set(&7u32,&n); n.into_val(&e)}]"#,
        ),
        "Prng" => match method {
            "seed" => Probe::args("seed:Bytes", "seed"),
            "fill" => Probe {
                setup: "let mut buf=bytes;",
                ..Probe::args("bytes:BytesN<16>", "&mut buf")
            },
            "shuffle" => Probe {
                setup: "let mut list=items;",
                ..Probe::args("items:Vec<u32>", "&mut list")
            },
            "gen" => Probe::default().typed("::<u64>"),
            "gen_len" => Probe::args("n:u32", "n").typed("::<Bytes>"),
            "gen_range" => Probe::args("lo:u64, hi:u64", "lo..=hi").typed("::<u64>"),
            "u64_in_range" => Probe::args("lo:u64, hi:u64", "lo..=hi"),
            _ => panic!("missing Prng::{method}"),
        },
        _ => panic!("missing {owner}::{method}"),
    }
}

fn environment(method: &str) -> Probe {
    match method {
        "current_contract_address" => Probe::default(),
        "custom_account" => Probe::default().then(".get_delegated_signers()"),
        "storage" => Probe::default().then(".persistent().has(&2u32)"),
        "events" => Probe::default().then(".publish((7u32,),true)"),
        "ledger" => Probe::default().then(".timestamp()"),
        "prng" => Probe::default().then(".gen::<u64>()"),
        "deployer" => Probe::args("salt:BytesN<32>", "")
            .then(".with_current_contract(salt).deployed_address()"),
        "logs" => Probe::default().then(r#".add("time", &[e.ledger().sequence().into_val(&e)])"#),
        "crypto" => Probe::args("data:Bytes", "").then(".sha256(&data)"),
        "crypto_hazmat" => Probe::default().then(".env().ledger().sequence()"),
        "executable_refs" => Probe::args("tag:String", "").then(".has(&tag)"),
        "authorize_as_current_contract" => {
            Probe::args("entries:Vec<InvokerContractAuthEntry>", "entries")
        }
        "invoke_contract" | "try_invoke_contract" => {
            let reply = Probe::args(
                "target:Address, name:Symbol, args:Vec<Val>",
                "&target,&name,args",
            );
            if method == "invoke_contract" {
                reply.typed("::<u32>")
            } else {
                reply.typed("::<u32,Error>").then(".unwrap().is_ok()")
            }
        }
        _ => panic!("missing Env::{method}"),
    }
}

fn storage(owner: &str, method: &str) -> Probe {
    match method {
        "has" | "remove" => Probe::args("key:u32", "&key"),
        "get" => Probe::args("key:u32", "&key").typed("::<u32,u32>"),
        "set" => Probe::args("key:u32,n:u32", "&key,&n"),
        "update" => Probe::args(
            "key:u32,n:u32",
            "&key, |old:Option<u32>| old.unwrap_or(n).wrapping_add(1)",
        )
        .typed("::<u32,u32>"),
        "try_update" => Probe::args(
            "key:u32,n:u32",
            "&key, |old:Option<u32>| if old.is_some() {
                Err(Error::from_contract_error(7))
            } else {Ok(n)}",
        )
        .typed("::<u32,u32,Error>"),
        "extend_ttl" if owner == "Instance" => Probe::args("", "20,100"),
        "extend_ttl_with_limits" if owner == "Instance" => Probe::args("", "100,10,90"),
        "extend_ttl" => Probe::args("key:u32", "&key,20,100"),
        "extend_ttl_with_limits" => Probe::args("key:u32", "&key,100,10,90"),
        _ => panic!("missing {owner}::{method}"),
    }
}

#[test]
fn every_service_and_client_receiver_has_identical_qualified_codegen() {
    let mut inventory = BTreeSet::new();
    let mut legacy_count = 0;
    for (source, deprecated) in [
        (include_str!("../../../parity/catalog.txt"), false),
        (include_str!("../../../parity/generated.txt"), false),
        (include_str!("../../../parity/legacy.tsv"), true),
    ] {
        for line in source.lines() {
            let (entry, witness) = line.split_once('\t').unwrap();
            let (owner, method) = entry.split_once('.').unwrap();
            if !GROUPS.iter().any(|(name, _)| *name == owner) || method == "new" {
                continue;
            }
            assert!(witness.contains('.'), "missing paired witness for {entry}");
            assert!(
                inventory.insert((owner, method)),
                "duplicate catalog entry {entry}"
            );
            legacy_count += usize::from(deprecated);
        }
    }
    assert_eq!(inventory.len(), 188);
    assert_eq!(legacy_count, 7);
    for (owner, count) in GROUPS {
        assert_eq!(
            inventory.iter().filter(|(name, _)| name == owner).count(),
            *count,
            "{owner}"
        );
    }
    let mut failures = Vec::new();
    for (owner, method) in inventory {
        if let Err(err) = probe(owner, method).check(owner, method) {
            failures.push(format!("{owner}.{method}: {err}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
