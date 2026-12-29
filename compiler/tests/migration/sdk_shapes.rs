//! Conservative syntax checks run before code generation, including for
//! source forms a future SDK may start accepting.
use super::suggest;

fn clauses(output: &str, body: &str, allow_log: bool) -> Option<Vec<String>> {
    let f: syn::ImplItemFn = syn::parse_str(&format!(
        "fn probe(e:Env, member:Address, x:u32, y:u32, hash:BytesN<32>, short:BytesN<8>, pair:(u32,u32)) {output} {{ {body} }}"
    ))
    .unwrap();
    suggest(&f.sig, &f.block, allow_log, &[])
}

fn ambiguous(output: &str, body: &str) {
    assert!(
        clauses(output, body, true).is_none(),
        "unexpected rule for {body}"
    );
}

#[test]
fn an_authorized_copy_needs_a_negated_presence_check_and_two_declared_tags() {
    let prefix =
        "let admin:Address=e.storage().instance().get(&Key::Old).unwrap(); admin.require_auth(); ";
    for guard in [
        "true",
        "!present",
        "e.storage().instance().has(&Key::New)",
        "!e.storage().temporary().has(&Key::New)",
        "!e.storage().instance().has(&Key::Old)",
        "!e.storage().instance().has(&Key::New)",
        "!e.storage().instance().has(&Other::New)",
        "!e.storage().instance().has(&NEXT)",
    ] {
        ambiguous(
            "",
            &format!("{prefix} if {guard} {{ e.storage().instance().set(&Key::New,&admin); }}"),
        );
    }
    ambiguous(
        "",
        &format!("{prefix} if !e.storage().instance().has(&Key::New) {{ set(admin); }}"),
    );
    ambiguous("", &format!("{prefix} publish(admin);"));
    ambiguous(
        "",
        "e.storage().instance().set(&Key::Old,&member);
         e.storage().instance().set(&Key::r#Old,&member);",
    );
}

#[test]
fn a_code_update_requires_the_stored_principal_and_a_concrete_wasm_hash() {
    let body = "let owner:Address=e.storage().instance().get(&K).unwrap();
        owner.require_auth();
        e.deployer().update_current_contract(ContractExecutable::Wasm(hash));";
    for (old, new) in [
        ("Address", "Account"),
        ("owner.require_auth", "member.require_auth"),
        ("e.storage().instance().get(&K).unwrap()", "member"),
        ("unwrap()", "unwrap_or(member)"),
        ("e.deployer()", "manager"),
        ("e.deployer()", "e.storage()"),
        ("ContractExecutable::Wasm(hash)", "plan"),
        (
            "ContractExecutable::Wasm",
            "ContractExecutable::ExternalRef",
        ),
        ("Wasm(hash)", "Wasm(short)"),
        ("Wasm(hash)", "Wasm(member)"),
        ("Wasm(hash)", "Wasm(pair)"),
        ("Wasm(hash)", "Wasm(find())"),
    ] {
        ambiguous("", &body.replace(old, new));
    }
}

#[test]
fn release_diagnostics_must_refer_to_the_sdk_log() {
    assert!(clauses("", r#"log!(&e,"claim",x);"#, false).is_none());
    let body = r#"let mut n:u32=e.storage().instance().get(&K).unwrap_or(0);
    log!(&e,"{}",n); n+=1; e.storage().instance().set(&K,&n); n"#;
    assert!(clauses("->u32", body, false).is_none());
    assert!(clauses("->u32", body, true).is_some());
}

#[test]
fn do_not_guess_a_default_or_turn_other_methods_into_checked_sums() {
    for (ty, body) in [
        ("", "e.storage().instance().remove(&K)"),
        (
            "->u64",
            "e.storage().instance().get(&K).unwrap_or_default()",
        ),
        (
            "->u32",
            "e.storage().instance().has(&K).unwrap_or_default()",
        ),
        ("->u32", "x.unwrap_or_default()"),
        ("->u32", "x.wrapping_add(y)"),
        ("->u32", "x.checked_sub(y).expect(\"negative\")"),
        ("->u32", "x.checked_add(3).expect(\"overflow\")"),
        ("->u32", "x.checked_add(MAX).expect(\"overflow\")"),
        ("->u32", "x.checked_add(y).expect(message())"),
        ("->u32", "x.checked_add(y).unwrap()"),
    ] {
        ambiguous(ty, body);
    }
}

#[test]
fn only_literal_or_named_payloads_and_unambiguous_domains_have_write_rules() {
    for body in [
        "e.storage().instance().remove(&K);",
        "e.storage().instance().extend_ttl(10, 10 + x);",
        "e.storage().instance().extend_ttl(10,20,30);",
        "e.storage().temporary().extend_ttl_with_limits(&K,30,10,15);",
        "e.storage().instance().set(&K,&x); let _ = y;",
        "e.storage().instance().set(&K,&x); e.storage().persistent().remove(&K);",
        "e.storage().instance().set(&Key::Pair(member,x),&y);",
        "e.storage().instance().set(&Key::Number(x),&y);",
        "e.storage().instance().set(&Key::Name(member.name()),&y);",
        "e.storage().instance().set(&make_key(member),&x);",
        "store.set(&K,&x);",
        "store.instance().set(&K,&x);",
        "e.storage().other().set(&K,&x);",
    ] {
        ambiguous("", body);
    }
    let rules = clauses(
        "",
        "e.storage().temporary().set(&Key::Claim(member),&y);",
        true,
    )
    .unwrap();
    assert!(rules.contains(&"modifies { temporary[Key::Claim(member)] }".to_string()));
}

#[test]
fn a_call_needs_a_known_client_target_and_exact_argument_list() {
    for body in [
        "let c=read(); c.balance(&x)",
        "let c=factory()(&e,&member); c.balance(&x)",
        "let c=RateClient::new(&e,&member); d.balance(&x)",
        "let c=RateClient::new(&e,&member); c.try_balance(&x)",
        "let c=Price::new(&e,&member); c.balance(&x)",
        "let c=RateClient::new(&e,&ADMIN); c.balance(&x)",
        "let c=RateClient::new(&e,&member); c.balance(&member)",
        "let c=RateClient::new(&e,&member); c.balance(&(x+y))",
        "let c=RateClient::new(&e,&member); c.balance(&CONST)",
    ] {
        ambiguous("->u32", body);
    }
}

#[test]
fn auth_aliases_and_counter_updates_must_match_the_whole_method() {
    let body = "member.require_auth(); let k=Key::Owner(member.clone());
        let mut n:u32=e.storage().temporary().get(&k).unwrap_or_default();
        n+=x; e.storage().temporary().set(&k,&n); n";
    for (old, new) in [
        ("member.require_auth()", "member.require_auth_for_args(())"),
        ("member.require_auth()", "member.require_auth(x)"),
        ("member.require_auth()", "ADMIN.require_auth()"),
        ("let mut n:u32", "let mut k:u32"),
        ("get(&k)", "get(&OTHER)"),
        ("unwrap_or_default()", "unwrap_or(7)"),
        ("n:u32", "n:u64"),
        ("n:u32", "n"),
        ("n+=x", "n=x"),
        ("n+=x", "n-=x"),
        ("n+=x", "n+=n"),
        ("n+=x", "n+=MAX"),
        ("n+=x", "n+=x+y"),
        ("set(&k,&n)", "set(&OTHER,&n)"),
        ("set(&k,&n)", "set(&k,&x)"),
        ("set(&k,&n); n", "set(&k,&n); x"),
        (
            "set(&k,&n); n",
            "set(&k,&n); Changed { x:n, y:n }.publish(&e); n",
        ),
        ("set(&k,&n); n", "set(&k,&n); change(n).publish(&e); n"),
        ("set(&k,&n); n", "set(&k,&n); note(n); n"),
        ("set(&k,&n); n", "set(&k,&n); n+1"),
        (
            "set(&k,&n); n",
            "set(&k,&n); e.storage().temporary().extend_ttl(&k,5,10); n",
        ),
        (
            "let mut n:u32=e.storage().temporary().get(&k).unwrap_or_default()",
            "let mut n:u32=0",
        ),
    ] {
        ambiguous("->u32", &body.replace(old, new));
    }
}

#[test]
fn limit_checks_reject_extra_effects_and_noncomplementary_outcomes() {
    let body = "let mut n:u32=e.storage().temporary().get(&K).unwrap_or(0);
        n+=1; if n<=MAX { e.storage().temporary().set(&K,&n); Ok(n) } else { Err(Failure::Limit) }";
    for (old, new) in [
        ("n+=1", "n+=x"),
        ("n<=MAX", "active"),
        ("n<=MAX", "n<MAX"),
        ("n<=MAX", "n<=n"),
        ("n<=MAX", "n<=n+1"),
        ("Ok(n)", "Ok(x)"),
        ("Ok(n)", "note(n); Ok(n)"),
        ("Err(Failure::Limit)", "Err(failure())"),
        ("Err(Failure::Limit)", "note(x); Err(Failure::Limit)"),
        ("else {", "else if active {"),
    ] {
        ambiguous("->Result<u32,Failure>", &body.replace(old, new));
    }
}

#[test]
fn scalar_getters_checked_additions_and_keyed_lease_frames_are_exact() {
    for (output, body, consequence) in [
        ("->u32", "e.storage().instance().get(&K).unwrap()", "ensures { result == old(instance[K]).unwrap() }"),
        ("->bool", "e.storage().persistent().get(&K).unwrap_or_default()", "ensures { result == old(persistent[K]).unwrap_or(false) }"),
        ("->u32", "e.storage().temporary().get(&K).unwrap_or_default()", "ensures { result == old(temporary[K]).unwrap_or(0) }"),
        ("->u32", r#"x.checked_add(y).expect("limit")"#, "traps_if { x > u32::MAX - y }"),
        ("", "e.storage().persistent().extend_ttl(&K,x,y);", "modifies { e.storage().persistent().extend_ttl(&K, x, y) }"),
        ("->u32", "let c=rates::RateClient::new(&e,&member); c.balance(&x,&y)", "calls { rates::RateClient::new(&e, &member).balance(&x, &y) }"),
        ("->u32", "let mut n:u32=e.storage().temporary().get(&K).unwrap_or(0); n+=x; e.storage().temporary().set(&K,&n); Changed { value:n }.publish(&e); n", "emits { Changed(result) }"),
        ("->Result<u32,Failure>", "let mut n:u32=e.storage().temporary().get(&K).unwrap_or(0); n+=1; if n<=MAX {e.storage().temporary().set(&K,&n);Ok(n)} else {Err(Failure::Limit)}", "ensures { result.is_ok() }"),
        ("", "let owner:Address=e.storage().instance().get(&K).unwrap(); owner.require_auth(); e.deployer().update_current_contract(ContractExecutable::Wasm(hash));", "requires_auth { instance[K].unwrap() }"),
    ] {
        let rules=clauses(output,body,true).unwrap_or_else(|| panic!("missing rules for {body}"));
        assert!(rules.iter().any(|r| r==consequence),"{body} -> {rules:?}");
    }
    ambiguous("->u32", "let c=member; c.balance(&x)");
}

#[test]
fn an_authorized_copy_preserves_an_existing_next_owner() {
    let tags = syn::parse_quote!(
        #[contracttype]
        enum Key {
            Old,
            New,
        }
    );
    let fun: syn::ImplItemFn = syn::parse_quote! {
        fn install(e:Env) {
            let admin:Address=e.storage().instance().get(&Key::Old).unwrap();
            admin.require_auth();
            if !e.storage().instance().has(&Key::New) {
                e.storage().instance().set(&Key::New,&admin);
            }
        }
    };
    let rules = suggest(&fun.sig, &fun.block, true, &[&tags]).unwrap();
    assert!(rules.iter().any(|r| r=="ensures { old(instance[Key::New]).is_none() || instance[Key::New] == old(instance[Key::New]) }"),"{rules:?}");
    // Ambiguous declarations must never create a storage frame.
    assert!(suggest(&fun.sig, &fun.block, true, &[&tags, &tags]).is_none());
}
