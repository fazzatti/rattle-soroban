//! SDK clients are generated lifetime-bearing Rust types. A borrowed
//! client receiver selects the same invocation as an ordinary method call.
use crate::{contract, error, model, rejected};
use rattle_soroban::{compile, compile_unverified, verifier::verify};

#[test]
fn borrowed_renamed_and_aliased_clients_select_one_owner_and_its_current_address() {
    let source = r#"
        mod billing {
            use soroban_sdk::contractclient;
            #[contractclient(name="Api")] pub trait Pricing {
                fn price(n:u32)->u32;
                fn ready()->bool;
            }
        }
        use billing::Api as Peer;
        type Reader<'a> = Desk<'a>;
        type Desk<'b> = Peer<'b>;
        type Fixed = Reader<'static>;
        type Mirror = Fixed;
        #[contractimpl] impl Test {
            pub fn query(e:Env, a:Address, b:Address, n:u32)->(u32,bool)
                calls { Peer::new(&e,&a).price(&n), Peer::new(&e,&b).ready() }
                ensures { result.0 == response(0) && result.1 == response(1) }
            {
                let mut c:Reader<'_>=Mirror::new(&e,&a);
                let first=Peer::price(&c,&n);
                c.address=b;
                let r:&Desk<'_>=&c;
                let shared=r;
                (first,<Peer<'_>>::ready(shared))
            }
        }"#;
    model(source);
    let wasm = |s: &str| compile_unverified(&contract(s)).unwrap().wasm;
    let dot = source
        .replace("Peer::price(&c,&n)", "c.price(&n)")
        .replace("<Peer<'_>>::ready(shared)", "shared.ready()");
    assert_eq!(wasm(source), wasm(&dot));
    let bad = rejected(&source.replace("c.address=b", "c.address=a"));
    assert!(bad.contains("call"), "{bad}");
}

#[test]
fn a_borrowed_receiver_selects_the_sdk_try_result_before_the_shorthand() {
    let source = r#"
        #[contracterror] #[repr(u32)] enum Fault { Paused=7 }
        #[contractclient(name="Peer")]
        trait Prices { fn price(e:&Env,n:u32)->Result<u32,Fault>; }
        #[contractimpl] impl Test {
            pub fn read(e:Env, to:Address, n:u32)->bool
                calls { Peer::try_price(&Peer::new(&e,&to),&n) }
                ensures { result == response(0).is_err() }
            {
                let c:Peer<'_>=Peer::new(&e,&to);
                matches!(Peer::try_price(&c,&n),Err(_))
            }
            pub fn legacy(to:Address,n:u32)->bool
                calls { Peer::try_price(to,n) }
                ensures { result == response(0).is_err() }
            {
                Peer::try_price(to,n).is_err()
            }
        }"#;
    model(source);
    let bad = rejected(&source.replace("Err(_)", "Ok(_)"));
    assert!(bad.contains("ensures"), "{bad}");
    model(&source.replace("Peer::new(&e,&to);", "Peer::<'static>::new(&e,&to);"));
}

#[test]
fn a_result_type_alias_does_not_lose_its_inner_success_layer_in_ufcs() {
    let source = r#"
        #[contracterror] #[repr(u32)] enum Fault { Paused=7 }
        type Reply = Result<u32,Fault>;
        #[contractclient(name="Peer")] trait Prices { fn price(n:u32)->Reply; }
        #[contractimpl] impl Test {
            pub fn read(e:Env, to:Address, n:u32)->u32
                calls { Peer::new(&e,&to).try_price(&n) }
            {
                let c:Peer<'static>=Peer::new(&e,&to);
                match Peer::try_price(&c,&n) {
                    Ok(Ok(Ok(amount))) => amount,
                    Err(Ok(err)) => err.get_code(),
                    _ => 0,
                }
            }
        }"#;
    model(source);
    let wrong = error(&source.replace("->Reply;", "->Result<u32,Fault>;"));
    assert!(wrong.contains("pattern"), "{wrong}");
}

#[test]
fn borrowed_temporary_clients_and_tokens_use_the_declared_methods() {
    model(
        r#"
        use soroban_sdk::token::{TokenClient as Token, StellarAssetClient as Asset};
        type Balance<'a> = Token<'a>;
        #[contractimpl] impl Test {
            pub fn query(e:Env, a:Address, who:Address)->(i128,Address)
                calls { token::balance(a,who), token::admin(a) }
                ensures { result.0 == response(0) && result.1 == response(1) }
            {
                let token:&Balance<'_>=&Token::new(&e,&a);
                let asset:Asset=Asset::new(&e,&a);
                let owner=&who;
                (Token::balance(token,owner), Asset::admin(&asset))
            }
        }"#,
    );
}

#[test]
fn imported_token_clients_keep_their_owner_even_under_a_generated_name_collision() {
    let source = r#"
        use soroban_sdk::token::TokenClient as Asset;
        #[contractclient(name="TokenClient")] trait Local { fn ready()->bool; }
        #[contractimpl] impl Test {
            pub fn query(e:Env, a:Address, who:Address)->(bool,i128)
                calls { TokenClient::new(&e,&a).ready(), token::balance(a,who) }
                ensures { result.0 == response(0) && result.1 == response(1) }
            {
                let local:TokenClient<'_>=TokenClient::new(&e,&a);
                let remote:Asset<'_>=Asset::new(&e,&a);
                (TokenClient::ready(&local), Asset::balance(&remote,&who))
            }
        }"#;
    model(source);
    let bad = error(&source.replace("balance(&remote", "balance(&local"));
    assert!(bad.contains("receiver, got TokenClient"), "{bad}");
    model(&source.replace("token::TokenClient as Asset", "token::Client as Asset"));
}

#[test]
fn an_ordinary_type_and_its_associated_type_are_not_client_handles() {
    model(
        r#"
        struct TokenClient(u32);
        trait Price { type Amount; fn price(&self) -> Self::Amount; }
        impl Price for TokenClient {
            type Amount=u32;
            fn price(&self)->u32 { self.0 }
        }
        #[contractimpl] impl Test {
            pub fn read(n:u32)->u32 reads {} ensures { result==n } {
                let local:TokenClient=TokenClient(n);
                let amount:<TokenClient as Price>::Amount=local.price();
                amount
            }
        }"#,
    );
}

#[test]
fn explicit_client_types_and_borrows_are_checked_before_address_fallback() {
    let source = r#"
        #[contractclient(name="Peer")] trait Price { fn price(n:u32)->u32; }
        #[contractclient(name="Other")] trait Also { fn price(n:u32)->u32; }
        type Fixed = Peer<'static>;
        #[contractimpl] impl Test {
            pub fn check(e:Env, to:Address, n:u32)->u32 {
                let c:Peer<'_>=Peer::new(&e,&to);
                Peer::price(&c,&n)
            }
        }"#;
    for (from, to, diagnostic) in [
        ("c:Peer<'_>", "c:Other<'_>", "matching Other"),
        ("c:Peer<'_>", "c:&Peer<'_>", "matching &Peer"),
        ("=Peer::new", "=&Peer::new", "matching Peer"),
        ("Peer::new(&e,&to)", "to", "matching Peer"),
        ("Peer::new(&e,&to)", "e.storage()", "matching Peer"),
        ("c:Peer<'_>", "(c,):Peer<'_>", "matching Peer"),
        ("c:Peer<'_>", "c:Peer<'ghost>", "invalid lifetime"),
        ("c:Peer<'_>", "c:Peer<u32>", "invalid lifetime"),
        ("c:Peer<'_>", "c:Fixed<'_>", "invalid lifetime"),
        ("Peer::price", "Other::price", "receiver, got Peer"),
        ("Peer::price", "Peer::price::<u32>", "no type parameters"),
        ("Peer::price(&c,&n)", "Peer::new(&e,&to)", "bind Peer::new"),
        ("Peer::price(&c,&n)", "Peer::price()", "expects 2 arguments"),
        (
            "Peer::price(&c,&n)",
            "let other:Env=Peer::price(&c,&n).env; other.ledger().sequence()",
            "expected the guest Env",
        ),
        (
            "Peer::price(&c,&n)",
            "Peer::price(&Other::new(&e,&to),&n)",
            "receiver, got Other",
        ),
        (
            "Peer::price(&c,&n)",
            "Peer::price(Peer::new(&e,&to),&n)",
            "borrow the Peer",
        ),
        ("&c,&n", "c,&n", "borrow the Peer"),
        ("&c,&n", "&c,&true", "U32"),
        ("&c,&n", "&c", "expects 1 arguments"),
        (
            "type Fixed = Peer<'static>",
            "type Fixed<'a> = Peer<'b>",
            "invalid lifetime",
        ),
        (
            "type Fixed = Peer<'static>",
            "type Fixed<'a> = u32",
            "type parameters",
        ),
        (
            "type Fixed = Peer<'static>",
            "type Fixed<'static> = Peer<'static>",
            "type parameters",
        ),
    ] {
        let issue = error(&source.replace(from, to));
        assert!(issue.contains(diagnostic), "{from} -> {to} gave {issue}");
    }
}

#[test]
fn the_paired_client_guest_proves_receiver_and_argument_order() {
    let source = include_str!("../parity/clients/contract.rt");
    let rust = &*crate::plain(include_str!("../parity/clients/contract.rt"));
    let output = compile(source, true).unwrap();
    assert_eq!(output.wasm, compile_unverified(rust).unwrap().wasm);
    verify(&output.wasm, &output.checks.unwrap().contracts, None).unwrap();
    let reordered = source.replace("trace * 10 + 3", "trace * 10 + 4");
    let bad = compile(&reordered, true).unwrap();
    let message = verify(&bad.wasm, &bad.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("ensures"), "{message}");
}
