//! Private service and client borrows use the caller's guest invocation.
//! Proof replay must see every effect of a helper, including nested calls.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, interface};

#[test]
fn borrowed_storage_obeys_the_callers_permissions_and_reads_the_same_slot() {
    let source = r#"
        use soroban_sdk::{contract, contractimpl, Address, Env, IntoVal, TryFromVal, Val};
        use soroban_sdk::storage::Persistent as Entries;
        type Records = Entries;
        type Rows = Records;
        fn read<K,V>(s:&Rows, key:&K)->Option<V>
            where V::Error:core::fmt::Debug, K:IntoVal<Env,Val>, V:TryFromVal<Env,Val>
        {
            Rows::get(s, key)
        }
        fn store(s:&Rows, user:&Address, key:&u32, n:u32) -> u32 {
            user.require_auth();
            let before=read::<_,u32>(s,key).unwrap_or(0);
            s.set(key,&n);
            before
        }
        #[contract] pub struct Book;
        #[contractimpl] impl Book {
            pub fn change(e:Env, who:Address, key:u32, n:u32)->u32
                requires_auth { who }
                reads { persistent[key] }
                modifies { persistent[key] }
                ensures { result == old(persistent[key]).unwrap_or(0) }
                ensures { persistent[key] == Some(n) }
            {
                let s:Rows=e.storage().persistent();
                store(&s,&who,&key,n)
            }
        }"#;
    model(source);
    let wasm = compile_unverified(&contract(source)).unwrap().wasm;
    let api = interface(&wasm, "BookApi").unwrap().source;
    assert!(api.contains("fn change"));
    assert!(!api.contains("fn store") && !api.contains("fn read"));
    for (from, to, error) in [
        ("user.require_auth();", "", "requires_auth"),
        ("reads { persistent[key] }", "reads {}", "reads"),
        ("modifies { persistent[key] }", "modifies {}", "modifies"),
        ("s.set(key,&n)", "s.set(key,&before)", "ensures"),
    ] {
        let failure = proof_error(&source.replace(from, to));
        assert!(failure.contains(error), "{from}: {failure}");
    }
}

#[test]
fn aliases_forward_services_and_keep_the_original_ledger_invocation() {
    let source = r#"
        use soroban_sdk::storage::{Storage, Instance};
        use soroban_sdk::ledger::Ledger;
        fn clock(l:&Ledger)->u32 {Ledger::sequence(l)}
        fn remember(s:&Instance,n:u32){s.set(&1u32,&n);}
        fn record(e:&Env,s:&Storage,n:u32) {
            remember(&s.instance(),n);
            let _=clock(&e.ledger());
        }
        #[contract] pub struct Board;
        #[contractimpl] impl Board {
            pub fn stamp(e:Env,a:Address)->(u32,u32)
                modifies { instance[1u32] }
                ensures { result.0==e.ledger().sequence() && result.1==1 }
                ensures { instance[1u32]==Some(result.0) }
            {
                let mut visits=0u32;
                let now=clock(&BoardClient::new(&e,&{visits+=1;a}).env.ledger());
                let all=&e.storage();
                record(&e,all,now);
                (now,visits)
            }
        }"#;
    model(source);
    let bad = proof_error(&source.replace("visits+=1", "visits+=2"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn two_calls_borrow_one_temporary_target_in_source_order() {
    let source = r#"
        type Reader<'a>=Peer<'a>;
        fn query<'a>(start:u32, c:&Reader<'a>, end:u32)->(u32,u32,u32) {
            (c.price(&start), Peer::price(c,&end), end)
        }
        #[contractclient(name="Peer")] trait Pricing {fn price(n:u32)->u32;}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn run(e:Env,target:Address,other:Address)->(u32,u32,u32)
                calls { Peer::new(&e,&target).price(&1u32), Peer::new(&e,&target).price(&3u32) }
                ensures { result.0==response(0) && result.1==response(1) && result.2==3 }
            {
                let mut i=0u32;
                query({i+=1;i},&Peer::new(&e,&{i+=1;target}),{i+=1;i})
            }
        }"#;
    model(source);
    for (from, to, reason) in [
        ("i+=1;target", "i+=1;other", "call"),
        ("c,&end", "c,&start", "call"),
        ("i+=1;target", "target", "ensures"),
    ] {
        let err = proof_error(&source.replace(from, to));
        assert!(err.contains(reason), "{from}: {err}");
    }
}

#[test]
fn nested_clients_keep_the_nested_result_and_the_current_address() {
    let source = r#"
        #[contracterror] #[repr(u32)] enum ErrorCode{Bad=7}
        #[contractclient(name="Peer")] trait Pricing {fn price(n:u32)->Result<u32,ErrorCode>;}
        fn ask(c:&Peer<'_>,n:u32)->bool {matches!(c.try_price(&n), Err(_))}
        fn forward(c:&Peer,n:u32)->bool {ask(c,n)}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn run(e:Env,a:Address,b:Address,n:u32)->(bool,bool)
                calls { Peer::new(&e,&a).try_price(&n), Peer::new(&e,&b).try_price(&n) }
                ensures { result.0==response(0).is_err() && result.1==response(1).is_err() }
            {
                let mut c=Peer::new(&e,&a);
                let bad=ask(&c,n);
                c.address=b;
                let r:&Peer<'_>=&c;
                (bad,forward(r,n))
            }
        }"#;
    model(source);
    let wrong = proof_error(&source.replace("c.address=b", "c.address=a"));
    assert!(wrong.contains("call"), "{wrong}");
    let wrong = proof_error(&source.replace("Err(_)", "Ok(_)"));
    assert!(wrong.contains("ensures"), "{wrong}");
}

#[test]
fn token_clients_and_service_aliases_are_not_wire_arguments() {
    model(
        r#"
        use soroban_sdk::token::TokenClient as Token;
        type Balance<'a>=Token<'a>;
        fn amount(c:&Balance<'_>,who:&Address)->i128{c.balance(who)}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn balance(e:Env,t:Address,who:Address)->i128
                calls { token::balance(t,who) }
                ensures { result==response(0) }
            {
                let c=Token::new(&e,&t);
                amount(&c,&who)
            }
        }"#,
    );
    model(
        r#"
        use soroban_sdk::deploy::DeployerWithAddress;
        fn use_target(d:&DeployerWithAddress,n:u32)->u32{let _=d.deployed_address();n}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {
            pub fn inspect(e:Env,a:Address,s:BytesN<32>)->u32 uses { get_contract_id } ensures {result==2} {
                let mut visits=0u32;
                use_target(&e.deployer().with_address({visits+=1;a},{visits+=1;s}),visits)
            }
        }"#,
    );
}

#[test]
fn an_automatic_client_and_a_service_can_share_a_generic_callback() {
    let source = r#"
        use soroban_sdk::storage::Temporary;
        fn save<F:FnOnce(u32)->u32>(s:&Temporary,k:u32,f:F)->u32 {
            let value=f(k);
            s.set(&k,&value);
            value
        }
        fn refresh(c:&VaultClient<'_>,s:&Temporary,k:u32)->u32 {
            save(s,k,|n:u32| c.fetch(&n))
        }
        #[contract] pub struct Vault;
        #[contractimpl] impl Vault {
            pub fn fetch(n:u32)->u32 ensures {result==n} {n}
            pub fn cache(e:Env,target:Address,k:u32)->u32
                calls { VaultClient::new(&e,&target).fetch(&k) }
                modifies { temporary[k] }
                ensures { result==response(0) && temporary[k]==Some(result) }
            {
                refresh(&VaultClient::new(&e,&target),&e.storage().temporary(),k)
            }
        }"#;
    model(source);
    let wrong = proof_error(&source.replace("s.set(&k,&value)", "s.set(&k,&k)"));
    assert!(wrong.contains("ensures"), "{wrong}");
}

#[test]
fn unrelated_owners_unsafe_borrows_and_escapes_are_rejected() {
    let run = |helper: &str, expr: &str| {
        diagnostic(&format!(
            r#"
        use soroban_sdk::storage::Persistent;
        #[contractclient(name="Peer")] trait Prices {{fn price()->u32;}}
        #[contractclient(name="Other")] trait Offers {{fn price()->u32;}}
        {helper}
        #[contract] pub struct Test;
        #[contractimpl] impl Test {{
            pub fn check(e:Env,a:Address,b:Address) {{
                let mut c=Peer::new(&e,&a);
                {expr}
            }}
        }}"#
        ))
    };
    for (helper, expr, reason) in [
        ("fn f(s:&Env,s:&Persistent){}", "", "shadows environment"),
        ("fn f(s:&mut Persistent){}", "", "immutable &"),
        (
            "fn f(c:&Peer<'_>)->Peer<'_>{c.clone()}",
            "",
            "invalid type parameters",
        ),
        ("fn f(c:&Peer<'_>){}", "f(&mut c);", "borrowed Peer"),
        (
            "fn f(s:&Persistent){}",
            "f(&e.storage().temporary());",
            "borrowed Persistent",
        ),
        (
            "fn f(s:&Persistent){}",
            "f(e.storage().persistent());",
            "borrowed Persistent",
        ),
        ("fn f(s:&Persistent){}", "f(&c);", "borrowed Persistent"),
        (
            "fn f(_:&Persistent){}",
            "",
            "give a borrowed SDK handle a name",
        ),
        ("fn f(x:&mut Peer<'_>){}", "f(&mut c);", "immutable &"),
        ("fn f(x:&Peer<'_>){}", "f(c);", "borrowed Peer"),
        (
            "fn f(x:&Peer<'_>){}",
            "f(&Other::new(&e,&a));",
            "borrowed Peer",
        ),
        (
            "fn f(x:&Peer<'_>){}",
            "f(&e.storage().persistent());",
            "borrowed Peer",
        ),
        (
            "fn f(x:&Peer<'_>,a:Address){x.address=a;}",
            "f(&c,b);",
            "needs let mut",
        ),
        (
            "fn f(x:&Peer<'_>,n:u32){}",
            "f(&c,{c.address=b;1u32});",
            "retarget",
        ),
        (
            "fn f(s:&Persistent){f(s)}",
            "f(&e.storage().persistent());",
            "recursive borrowed",
        ),
        (
            "fn f(s:&Persistent)->Persistent{s.clone()}",
            "",
            "unsupported Soroban type",
        ),
        ("fn f(s:&Peer<'bad>){}", "", "invalid lifetime"),
        (
            "fn f<T>(s:&Persistent)->T{panic!()}",
            "let _:Option<u32>=Some(7u32).map(f::<u32>);",
            "pass an SDK handle",
        ),
    ] {
        let error = run(helper, expr);
        assert!(error.contains(reason), "{helper} {expr}: {error}");
    }
    let bad=diagnostic("use soroban_sdk::storage::Persistent; #[contract]pub struct Test; #[contractimpl]impl Test{pub fn leak(s:&Persistent){}}");
    assert!(bad.contains("unsupported Soroban type"), "{bad}");
}
