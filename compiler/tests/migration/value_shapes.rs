//! Probe partial and ambiguous SDK idioms before semantic resolution.
//! No unknown expression is safe to reproduce in a specification.
use super::suggest;
use syn::{ImplItem, Item};

fn infer(source: &str, macros: bool) -> Option<Vec<String>> {
    let parsed = syn::parse_file(source).unwrap();
    let items = parsed.items.iter().collect::<Vec<_>>();
    let method = items
        .iter()
        .find_map(|i| {
            let Item::Impl(i) = i else { return None };
            i.items.iter().find_map(|x| match x {
                ImplItem::Fn(f) if f.sig.ident == "run" => Some(f),
                _ => None,
            })
        })
        .unwrap();
    suggest(&method.sig, &method.block, macros, &items)
}

fn reject_variants(source: &str, variants: &[(&str, &str)]) {
    assert!(infer(source, true).is_some(), "{source}");
    for (a, b) in variants {
        let edited = source.replace(a, b);
        assert_ne!(edited, source);
        assert!(infer(&edited, true).is_none(), "{edited}");
    }
}

#[test]
fn only_complete_scalar_and_vector_expressions_can_be_replayed() {
    let probe = |body: &str, macros| {
        infer(
            &format!("impl C {{ fn run(e: Env, n: u32, flag: bool, row: Row)->u32 {{ {body} }} }}"),
            macros,
        )
    };
    for body in [
        "if flag { n } else if flag { 2 } else { 3 }",
        "if flag { log(); n } else { 0 }",
        "if CONST { n } else { 0 }",
        "if flag { n } else { false }",
        "if n == 2 { Ok(n) } else { Err(F::Invalid) }",
        "if n % 1 == 0 { Ok(n) } else { Err(F::Invalid) }",
        "if n % 2 == 2 { Ok(n) } else { Err(F::Invalid) }",
        "if n % 2 != 1 { Ok(n) } else { Err(F::Invalid) }",
        "if n % 2 == 1 { Ok(n) } else { Err(f()) }",
        "if n % 2 == 1 { Ok(0) } else { Err(F::Invalid) }",
        "if n % n == 1 { Ok(n) } else { Err(F::Invalid) }",
        "if n > 2 { n } else { 0 }",
        "!n",
        "vec![&e, row.0]",
        "vec![&e, unknown.field]",
        "vec![&e, row.unit, make_value()]",
        "vec![&other, row.unit]",
        "vec![&e, symbol_short!(NAME)]",
        "emit![&e, row.unit]",
    ] {
        assert!(probe(body, true).is_none(), "{body}");
    }
    assert!(probe("vec![&e, row.unit]", false).is_none());
}

#[test]
fn event_reconstruction_rejects_unbound_payloads_and_extra_effects() {
    reject_variants(
        "#[contractevent] struct Notice { account: Address, price:u32 }
        impl C { fn run(e:Env, owner:Address, n:u32)->Address{
            owner.require_auth(); Notice{account:owner.clone(),price:n}.publish(&e); owner
        }}",
        &[
            ("require_auth()", "require_auth_for_args(())"),
            ("owner.require_auth", "other.require_auth"),
            ("Notice{account:owner.clone(),price:n}", "notice"),
            ("account:owner.clone()", "account:foreign()"),
            ("price:n", "price:UNKNOWN"),
            ("price:n", "price:n,..other"),
            ("publish(&e)", "publish(&other)"),
            ("#[contractevent]", "#[contracttype]"),
            ("impl C", "struct Notice {} impl C"),
        ],
    );
}

#[test]
fn record_updates_need_the_same_getter_receiver_fields_and_write() {
    reject_variants(
        "#[contracttype] struct Record { last:u32, balance:u32 }
        impl C {
           fn run(e: Env, credit:u32) -> u32 {
              let mut s = Self::read(e);
              s.balance += credit;
              s.last = credit;
              e.storage().temporary().set(&TAG,&s);
              s.balance
           }
           fn read(e: Env) -> Record {
               e.storage().temporary().get(&TAG).unwrap_or(Record{last:0,balance:0})
           }
        }",
        &[
            ("Self::read(e)", "initial"),
            ("Self::read(e)", "read(e)"),
            ("Self::read(e)", "Other::read(e)"),
            ("Self::read(e)", "Self::read(other)"),
            ("Self::read(e)", "Self::read(new_environment())"),
            ("Self::read(e)", "Self::load(e)"),
            ("Record{last:0,balance:0}", "DEFAULT"),
            ("Record{last:0,balance:0}", "Record{last:n,balance:0}"),
            ("Record{last:0,balance:0}", "Record{0:0,1:0}"),
            ("-> Record", "-> Alternate"),
            ("balance:u32", "balance:u64"),
            ("s.last =", "s.balance ="),
            ("s.last =", "other.last ="),
            ("s.last =", "n ="),
            ("s.last = credit", "s.last = other"),
            ("+= credit", "-= credit"),
            ("set(&TAG", "set(&OTHER"),
            ("set(&TAG,&s)", "set(&TAG,&other)"),
            (
                "e.storage().temporary().get",
                "trace(); e.storage().temporary().get",
            ),
        ],
    );
}

#[test]
fn a_same_named_method_in_a_different_impl_cannot_supply_the_getter() {
    let record: Item = syn::parse_quote! {
        #[contracttype] struct Record { last: u32, balance: u32 }
    };
    let owner: Item = syn::parse_quote! {
        impl Account {
            fn run(e: Env) -> Record { Self::read(e) }
            fn read(e: Env) -> Record {
                e.storage().temporary().get(&TAG).unwrap_or(Record { last: 0, balance: 0 })
            }
        }
    };
    let Item::Impl(block) = &owner else {
        unreachable!()
    };
    let ImplItem::Fn(run) = &block.items[0] else {
        unreachable!()
    };
    let lookup = syn::parse_quote!(Self::read(e));
    let items = [&record, &owner];
    let own = super::associated(&items, &run.sig, &lookup).unwrap();
    assert_eq!(own.slot, "temporary[TAG]");

    // Both methods have the same spelling, but the second signature
    // belongs to a different module outside the inspected declarations.
    let other: syn::Signature = syn::parse_quote!(fn run(e: Env) -> Record);
    assert!(super::associated(&items, &other, &lookup).is_none());
}

#[test]
fn guarded_counters_reject_different_targets_aliased_keys_and_skipped_updates() {
    let body = r#"
        const KEY:Symbol=symbol_short!("value");
        const TARGET:Symbol=symbol_short!("access");
        impl C {
            fn run(e:Env)->Result<u32,Failure> {
                let target:Address=e.storage().instance().get(&TARGET).unwrap();
                let c=AccessClient::new(&e,&target);
                if c.off() { return Err(Failure::Locked); }
                let mut n:u32=e.storage().instance().get(&KEY).unwrap_or(0);
                n+=4;
                e.storage().instance().set(&KEY,&n);
                e.storage().instance().extend_ttl(1,2);
                Ok(n)
            }
        }"#;
    assert!(infer(body, false).is_none());
    reject_variants(
        body,
        &[
            ("target:Address", "target:u32"),
            (
                "target:Address=e.storage().instance().get(&TARGET).unwrap()",
                "target=other",
            ),
            ("AccessClient::new(&e,&target)", "peer"),
            ("AccessClient::new", "AccessClient::build"),
            ("c.off()", "paused"),
            ("c.off()", "other.off()"),
            ("c.off()", "c.try_off()"),
            ("return Err(Failure::Locked)", "Err(Failure::Locked)"),
            ("return Err(Failure::Locked)", "return locked"),
            ("return Err(Failure::Locked)", "return Ok(0)"),
            (
                "n:u32=e.storage().instance().get(&KEY).unwrap_or(0)",
                "n:u32=0",
            ),
            ("n+=4", "n+=0"),
            ("n+=4", "increment()"),
            ("unwrap_or(0)", "unwrap_or(1)"),
            ("set(&KEY", "set(&OTHER"),
            ("extend_ttl(1,2)", "remove(&KEY)"),
            (r#"symbol_short!("value")"#, "ALIAS"),
            (r#"symbol_short!("value")"#, r#"symbol_short!("access")"#),
            (r#"symbol_short!("access")"#, r#"other!("access")"#),
            ("const KEY", "const TARGET:Symbol=ALIAS; const KEY"),
        ],
    );
}

#[test]
fn recovered_conditions_keep_the_exact_result_and_failure_domain() {
    for (ret, body, want) in [
        ("bool", "!flag", "ensures { result == !flag }"),
        (
            "u32",
            "if flag { x } else { 8 }",
            "ensures { result == if flag { x } else { 8 } }",
        ),
        (
            "Result<u32,Failure>",
            "if x%5==3 { Ok(x) } else { Err(Failure::Bad) }",
            "traps_if { x % 5 != 3 }",
        ),
        (
            "Vec<Symbol>",
            r#"vec![&e,symbol_short!("aa"),symbol_short!("bb")]"#,
            r#"ensures { result.get_unchecked(1) == symbol_short!("bb") }"#,
        ),
    ] {
        let rules = infer(
            &format!("impl C {{ fn run(e:Env,x:u32,flag:bool)->{ret}{{{body}}} }}"),
            true,
        )
        .unwrap_or_else(|| panic!("missing rules for {body}"));
        assert!(rules.iter().any(|r| r == want), "{body} -> {rules:?}");
    }
}
