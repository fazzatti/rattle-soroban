use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

#[test]
fn update_reads_the_old_value_then_returns_what_it_stored() {
    let proof = model(
        r#"
    const N:Symbol=symbol_short!("n");
    #[contractimpl] impl Test {
        pub fn add(e:Env)->u32
          reads { instance[N] } modifies { instance[N] }
          ensures { instance[N]==Some(result) }
          ensures { result==old(instance[N]).unwrap_or(0)+1 }
        {
            e.storage().instance().update(&N, |v| v.unwrap_or(0)+1)
        }
    }"#,
    );
    assert!(proof.contains("add"));
}

#[test]
fn update_captures_a_composite_key_before_evaluating_the_closure() {
    let proof = model(
        r#"
    #[contracttype] enum Key { Item(Address,u32) }
    #[contractimpl] impl Test {
        pub fn replace(e:Env, a:Address, x:u32) -> u32
          reads { persistent[Key::Item(a,1)] }
          modifies { persistent[Key::Item(a,1)] }
          ensures { persistent[Key::Item(a,1)]==Some(x) && result==x }
        {
            let key = Key::Item(a,1u32);
            e.storage().persistent().update::<_,u32>(&key, |_| x)
        }
    }"#,
    );
    assert!(proof.contains("replace"));
}

#[test]
fn an_update_can_infer_its_type_from_a_previous_write() {
    let proof = model(
        r#"
    const N:Symbol=symbol_short!("n");
    #[contractimpl] impl Test {
        pub fn reset(e:Env, x:u64)
          reads { temporary[N] } modifies { temporary[N] }
          ensures { temporary[N]==Some(x) }
        {
            let s=e.storage().temporary();
            s.set(&N,&0u64);
            s.update(&N, |v| v.unwrap()+x);
        }
    }"#,
    );
    assert!(proof.contains("reset"));
}

#[test]
fn try_update_returns_the_written_value_only_on_success() {
    let proof = model(
        r#"
    const N:Symbol=symbol_short!("n");
    #[contracterror] enum UpdateError { Invalid=1 }
    #[contractimpl] impl Test {
        pub fn save(e:Env, ok:bool)->bool
          reads { instance[N] } modifies { instance[N] }
          ensures { result==ok }
          ensures { !ok || instance[N]==Some(9) }
          ensures { ok || instance[N]==old(instance[N]) }
        {
            let r=e.storage().instance().try_update::<_,u32,UpdateError>(&N, |v| {
                if ok { Ok(9) } else { Err(UpdateError::Invalid) }
            });
            r.is_ok()
        }
    }"#,
    );
    assert!(proof.contains("save"));
}

#[test]
fn try_update_accepts_an_explicitly_typed_closure() {
    let wasm = compile_unverified(&contract(
        r#"
    #[contracterror] enum UpdateError { Invalid=1 }
    #[contractimpl] impl Test {
        pub fn touch(e:Env) {
            e.storage().instance().try_update(&1u32, |v:Option<u64>| -> Result<u64,UpdateError> {
                Ok(v.unwrap_or(0))
            });
        }
    }"#,
    ))
    .unwrap()
    .wasm;
    assert!(wasm.starts_with(b"\0asm"));
}

#[test]
fn update_can_use_a_return_annotation_to_infer_the_entry_type() {
    let proof = model(
        r#"
    #[contractimpl] impl Test {
        pub fn touch(e:Env)->bool
            reads { temporary[1u32] } modifies { temporary[1u32] }
            ensures { result }
        {
            e.storage().temporary().update(&1u32, |v| -> bool { true })
        }
    }"#,
    );
    assert!(proof.contains("touch"));
}

#[test]
fn an_undeclared_storage_callback_is_rejected() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, callback); }}").contains("local callback, got callback"));
}

#[test]
fn a_function_item_infers_the_stored_type_without_a_use_site_hint() {
    model(
        r#"
        fn next(old: Option<u32>) -> u32 { old.unwrap_or(0) + 3 }
        #[contractimpl] impl Test {
            pub fn bump(e:Env) -> u32
                reads { persistent[6u32] } modifies { persistent[6u32] }
                ensures { result == old(persistent[6u32]).unwrap_or(0) + 3 }
                ensures { persistent[6u32] == Some(result) }
            {
                let value = e.storage().persistent().update(&6u32, next);
                value
            }
        }
    "#,
    );
}

#[test]
fn bound_updates_share_reborrowed_captures_and_evaluate_keys_once() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn twice(e:Env, key:u32) -> bool
                reads { temporary[key] } modifies { temporary[key] }
                ensures { result && temporary[key] == Some(7) }
            {
                let s = e.storage().temporary();
                let mut keys = 0u32;
                let mut calls = 0u32;
                let mut add = |v: Option<u32>| {
                    calls += 1;
                    v.unwrap_or(0) + calls
                };
                s.set(&key, &4u32);
                let first = s.update(&{keys += 1; key}, &mut add);
                let second = s.update(&{keys += 1; key}, add);
                first == 5 && second == 7 && keys == 2 && calls == 2
            }
        }
    "#;
    model(source);
    let err = crate::rejected(&source.replace("calls == 2", "calls == 1"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn a_function_item_distinguishes_a_stored_void_from_absence() {
    model(
        r#"
        fn classify(old:Option<Val>) -> Val {
            old.unwrap_or(Val::from_u32(7).to_val())
        }
        #[contractimpl] impl Test {
            pub fn inspect(e:Env, key:u32) -> (bool, bool)
                reads { temporary[key] } modifies { temporary[key] }
                ensures { !result.0 }
                ensures { result.1 }
            {
                let store = e.storage().temporary();
                store.remove(&key);
                let absent = store.update(&key, classify);
                store.set(&key, &().to_val());
                let present = store.update(&key, classify);
                (absent.is_void(), present.is_void())
            }
        }
    "#,
    );
}

#[test]
fn a_move_closure_keeps_private_state_across_a_reborrow_and_transfer() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn twice(e:Env, key:u32) -> bool
                reads { persistent[key] } modifies { persistent[key] }
                ensures { result && persistent[key] == Some(5) }
            {
                let store = e.storage().persistent();
                store.remove(&key);
                let mut step = 1u32;
                let mut add = move |old: Option<u32>| {
                    step += 1;
                    old.unwrap_or(0) + step
                };
                let first = store.update(&key, &mut add);
                let second = store.update(&key, add);
                first == 2 && second == 5 && step == 1
            }
        }
    "#,
    );
}

#[test]
fn a_named_function_returns_a_typed_error_without_overwriting_the_entry() {
    model(
        r#"
        #[contracterror] enum UpdateError { Exists=4 }
        fn create(previous: Option<u32>) -> Result<u32,UpdateError> {
            if previous.is_some() { Err(UpdateError::Exists) } else { Ok(7) }
        }
        #[contractimpl] impl Test {
            pub fn create_once(e:Env) -> bool
                reads { instance[4u32] } modifies { instance[4u32] }
                ensures { result == old(instance[4u32]).is_none() }
                ensures { instance[4u32] == Some(old(instance[4u32]).unwrap_or(7)) }
            {
                e.storage().instance().try_update(&4u32, create).is_ok()
            }
        }
    "#,
    );
}

#[test]
fn a_caught_local_error_keeps_the_closures_write_and_not_a_final_set() {
    model(
        r#"
        #[contractimpl] impl Test {
            pub fn checked(e:Env, ok:bool) -> u32
                reads { persistent[3u32] } modifies { persistent[3u32] }
                ensures { result == if ok { 8 } else { 5 } }
                ensures { persistent[3u32] == Some(if ok { 8 } else { 9 }) }
            {
                let store = e.storage().persistent();
                store.set(&3u32, &5u32);
                let apply = |old:Option<u32>| -> Result<u32,u32> {
                    store.set(&3u32, &9u32);
                    if !ok { return Err(old.unwrap()); }
                    Ok(old.unwrap()+3)
                };
                match store.try_update(&3u32, apply) {
                    Ok(written) => written,
                    Err(saved) => saved,
                }
            }
        }
    "#,
    );
}

#[test]
fn a_helper_forwards_one_callback_without_consuming_it_during_inference() {
    model(
        r#"
        fn save(e:Env, f:impl FnOnce(Option<u32>) -> u32) -> u32 {
            e.storage().instance().update(&1u32, f)
        }
        #[contractimpl] impl Test {
            pub fn save_once(e:Env) -> bool
                reads { instance[1u32] } modifies { instance[1u32] }
                ensures { result && instance[1u32] == Some(1) }
            {
                let mut n = 0u32;
                let f = |_| { n += 1; n };
                let value = save(e, f);
                value == 1 && n == 1
            }
        }
    "#,
    );
}

#[test]
fn callback_signatures_and_ownership_are_checked_before_a_storage_write() {
    for (function, body, expected) in [
        ("fn f(x:&Option<u32>)->u32{0}", "s.update(&k, f);", "one Option<T> by value"),
        ("fn f(x:Option<u32>,y:u32)->u32{0}", "s.update(&k, f);", "one Option<T> by value"),
        ("fn f(x:u32)->u32{x}", "s.update(&k, f);", "must be an Option"),
        ("fn f(x:Option<u32>)->bool{true}", "s.update(&k, f);", "must return the stored type"),
        ("fn f(e:Env,x:Option<u32>)->u32{0}", "s.update(&k, f);", "local callback"),
        ("fn f(x:Option<u32>)->u32{0}", "let f=7u32; s.update(&k, f);", "not a storage callback"),
        ("", "let mut n=0u32; let f=|x:Option<u32>|{n+=1;n}; s.update(&k, &f);", "cannot mutate captured state"),
        ("", "let f=|x:Option<u32>|x.unwrap_or(3); s.try_update(&k, f);", "specify the Result"),
        ("", "let f=|x:Option<u32>|x.unwrap_or(3); let a=f(None); s.update::<_,bool>(&k,f);", "must return the stored type"),
        ("fn twice(e:Env,f:impl FnOnce(Option<u32>)->u32){let s=e.storage().temporary();s.update(&1u32,f);s.update(&2u32,f);}", "twice(e, |_| 4u32);", "cannot be reused"),
    ] {
        let source=format!("{function} #[contractimpl] impl Test {{pub fn run(e:Env,k:u32){{let s=e.storage().instance();{body}}}}}");
        let err=error(&source);
        assert!(err.contains(expected), "{body}: expected {expected}, got {err}");
    }
}

#[test]
fn update_requires_a_single_argument() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, |a,b| a); }}").contains("one Option"));
}

#[test]
fn asynchronous_updates_are_rejected() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, async |a| a); }}").contains("one Option"));
}

#[test]
fn a_bare_value_cannot_stand_in_for_a_missing_entry() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, |a:u32| a); }}").contains("must be an Option"));
}

#[test]
fn an_unconstrained_update_needs_a_type_hint() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, |v| 9); }}").contains("annotate the update closure"));
}

#[test]
fn an_unconstrained_try_update_needs_a_value_type() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().try_update(&1u32, |v| Ok(9)); }}").contains("annotate the update closure"));
}

#[test]
fn try_update_requires_an_error_type() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().try_update(&1u32, |v:Option<u32>| Ok(9)); }}").contains("specify the Result"));
}

#[test]
fn try_update_must_preserve_the_stored_type() {
    assert!(error("#[contracterror] enum UpdateError { Bad=4 } #[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().try_update::<_,u32,UpdateError>(&1u32, |v:Option<bool>| Ok(9)); }}").contains("return the stored type on success"));
}

#[test]
fn update_checks_the_declared_closure_output() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update::<_,u32>(&1u32, |v| -> bool {true}); }}").contains("update must return the stored type"));
}

#[test]
fn an_update_return_is_local_and_the_new_value_is_stored() {
    model(
        r#"const N: Symbol=symbol_short!("n");
    #[contractimpl] impl Test {
        pub fn f(e:Env,b:bool)->u32
          reads { instance[N] } modifies { instance[N] }
          ensures { result == if b { 10 } else { 1 } }
          ensures { instance[N] == Some(result-1) }
        {
            let n: u32 = e.storage().instance().update(&N, |v| { if b { return 9; } 0 });
            n + 1
        }
    }"#,
    );
}

#[test]
fn an_early_exit_inside_an_update_loop_never_becomes_a_contract_return() {
    let src=contract("#[contractimpl] impl Test {pub fn bump(e:Env,b:bool)->u32{e.storage().instance().update(&1,|v|{while b {return 2;} 0})}}");
    compile_unverified(&src).unwrap();
}

#[test]
fn try_update_keeps_the_explicit_type_while_inferring_its_partner() {
    let source = r#"
        #[contracterror] enum Denied { Paused=3 }
        fn insert(x: Option<u32>) -> Result<u32, Denied> {
            if x.is_some() { Err(Denied::Paused) } else { Ok(3) }
        }
        #[contractimpl] impl Test {
            pub fn change(e: Env, accept: bool) -> bool
                reads { persistent[7u32] } modifies { persistent[7u32] }
                ensures { result && persistent[7u32] == Some(if accept { 4 } else { 3 }) }
            {
                let s = e.storage().persistent();
                s.remove(&7u32);
                let first = s.try_update::<_,u32,_>(&7u32, insert);
                let second: Result<u32,Denied> = s.try_update::<u32,_,_>(&7, |v| {
                    if accept { Ok(v.unwrap()+1) } else { Err(Denied::Paused) }
                });
                let f = |x: Option<u32>| -> Result<u32,Denied> {
                    if x.is_some() { Err(Denied::Paused) } else { Ok(7) }
                };
                let third = s.try_update::<_,_,Denied>(&7u32, f);
                first.unwrap()==3 && second.is_ok()==accept && third.is_err()
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("else { 3 }", "else { 4 }"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn storage_update_rejects_conflicting_and_missing_type_arguments() {
    for (call, expected) in [
        (
            "s.try_update::<_,bool,_>(&1u32,f)",
            "return the stored type",
        ),
        ("s.try_update::<_,_,u64>(&1u32,f)", "return the stored type"),
        ("s.try_update::<bool,_,_>(&1u32,f)", "expected Bool"),
        (
            "s.try_update::<_,u32,_>(&1u32, |_| Ok(8))",
            "specify the Result",
        ),
        (
            "s.try_update::<_,_,u32>(&1u32, |_| Ok(8))",
            "annotate the update",
        ),
        ("s.try_update::<_,u32>(&1u32,f)", "try_update::<K, V, E>"),
    ] {
        let source = format!(
            "#[contracterror] enum Denied{{Busy=3}}
             fn f(x:Option<u32>)->Result<u32,Denied>{{Ok(2)}}
             #[contractimpl] impl Test {{pub fn bad(e:Env){{let s=e.storage().instance();{call};}}}}"
        );
        let reason = error(&source);
        assert!(reason.contains(expected), "{call}: {reason}");
    }
}

#[test]
fn a_stored_void_is_present_but_the_inner_option_is_none_on_the_next_read() {
    let source = r#"
        const FLAG: Symbol = symbol_short!("FLAG");
        #[contracterror] enum Failure { Occupied=4 }
        #[contractimpl] impl Test {
            pub fn inspect(e: Env, seed: u32) -> (bool,bool,bool,bool)
                reads { temporary[FLAG] } modifies { temporary[FLAG] }
                ensures { result.0 == (seed != 1) && result.1 }
                ensures { result.2 == (seed < 2) }
                ensures { result.3 == result.2 }
            {
                let s = e.storage().temporary();
                if seed == 0 {
                    s.remove(&FLAG);
                } else if seed == 1 {
                    s.set(&FLAG, &Some(Val::from_void().to_val()));
                } else {
                    s.set(&FLAG, &Some(Val::from_u32(seed).to_val()));
                }
                let saved = s.update::<_,Option<Val>>(&FLAG, |old| {
                    match old {
                        None => Some(Val::from_void().to_val()),
                        Some(None) => None,
                        Some(Some(_)) => Some(Val::from_u32(7).to_val()),
                    }
                });
                let stored: Option<Option<Val>> = s.get(&FLAG);
                let changed = s.try_update::<_,_,Failure>(&FLAG, |old: Option<Option<Val>>| {
                    if old.is_some_and(|v| v.is_none()) {
                        Ok(Some(Val::from_void().to_val()))
                    } else {
                        Err(Failure::Occupied)
                    }
                });
                (saved.is_some(), stored.is_some(), stored.unwrap().is_none(), changed.is_ok_and(|v| v.is_some()))
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("seed != 1", "seed > 1"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn a_tuple_update_normalizes_text_and_bytes_after_evaluating_its_key_once() {
    let source = r#"
        const KEY: Symbol = symbol_short!("SCORE");
        #[contracterror] enum Denied { Paused=4 }
        #[contractimpl] impl Test {
            pub fn score(e: Env, accept: bool) -> (bool, u32, u32)
                reads { temporary[(KEY,"Code",[1u8,2])] }
                modifies { temporary[(KEY,"Code",[1u8,2])] }
                ensures { result.0 == accept && result.2 == 2 }
                ensures { result.1 == old(temporary[(KEY,"Code",[1u8,2])]).unwrap_or(0) + if accept { 1 } else { 0 } }
            {
                let s = e.storage().temporary();
                let mut calls = 0u32;
                let changed = s.try_update::<_,u32,_>(
                    &({ calls+=1; KEY }, "Code", [1u8,2]), |old| -> Result<u32,Denied> {
                        calls+=1;
                        if accept { Ok(old.unwrap_or(0)+1) } else { Err(Denied::Paused) }
                    });
                let name = "Code";
                let wire = (KEY, String::from_str(&e, name), Bytes::from_array(&e,&[1u8,2]));
                (changed.is_ok(), s.get::<_,u32>(&wire).unwrap_or(0), calls)
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("result.2 == 2", "result.2 == 1"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn nested_tuple_key_parts_use_the_same_slice_as_the_direct_key() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn put(e: Env, code: BytesN<4>, n: u32) -> u32
                reads { instance[(7u32,("Hi",code.to_array()))] }
                modifies { instance[(7u32,("Hi",code.to_array()))] }
                ensures { result == n }
            {
                let s=e.storage().instance();
                let bytes=code.to_array();
                let key=(7u32, ("Hi", &bytes[..]));
                s.set(&key, &n);
                s.get::<_,u32>(&(7u32, ("Hi",bytes))).unwrap()
            }
        }"#;
    model(source);
    let failure =
        crate::rejected(&source.replace("modifies { instance[(7u32", "modifies { instance[(8u32"));
    assert!(failure.contains("modifies"), "{failure}");
    let invalid = error("#[contractimpl] impl Test{pub fn f(e:Env){e.storage().temporary().has(&(true,[1u32,2]));}}");
    assert!(invalid.contains("fixed arrays are local"), "{invalid}");
}

#[test]
fn a_tuple_update_aliases_the_bytes_n_payload_of_a_tagged_key() {
    let source = r#"
        #[contracttype] enum Key { Item(BytesN<4>) }
        #[contractimpl] impl Test {
            pub fn patch(e: Env, code: BytesN<4>, n: u32) -> u32
                reads { persistent[(symbol_short!("Item"),code)] }
                modifies { persistent[Key::Item(code)] }
                ensures { result == n }
                ensures { persistent[(symbol_short!("Item"),code.to_array())] == Some(n) }
            {
                let s=e.storage().persistent();
                let key=Key::Item(code.clone());
                let raw = code.to_array();
                s.update::<_,u32>(&(symbol_short!("Item"), &raw[..]), |_| n);
                s.get(&key).unwrap()
            }
        }"#;
    model(source);
    let wrong = source.replace(
        "modifies { persistent[Key::Item(code)] }",
        "modifies { persistent[(symbol_short!(\"Other\"),code)] }",
    );
    let failure = crate::rejected(&wrong);
    assert!(failure.contains("modifies"), "{failure}");
}

#[test]
fn typed_errors_in_tail_arms_and_early_returns_constrain_the_callback_once() {
    let source = r#"
        #[contracterror] enum Denied { Paused=3, Taken=4 }
        #[contractimpl] impl Test {
            pub fn change(e: Env, accept: bool) -> (bool, bool, bool, u32)
                reads { instance[9u32] } modifies { instance[9u32] }
                ensures { result.0 == accept && !result.1 && result.2 == !accept }
                ensures { result.3 == 2 }
                ensures { instance[9u32] == Some(if accept { 1 } else { 7 }) }
            {
                let s=e.storage().instance();
                s.remove(&9u32);
                let mut calls=0u32;
                let first=s.try_update::<_,u32,_>(&9u32, |_| {
                    calls+=1;
                    if !accept { return Err(Denied::Paused); }
                    Ok(1)
                });
                let f=|old:Option<u32>| {
                    calls+=1;
                    if old.is_some() { Err(Denied::Taken) } else { Result::Err(Denied::Paused) }
                };
                let second=s.try_update::<_,u32,_>(&9u32,f);
                let third=s.try_update(&9u32, |old:Option<u32>| match old {
                    None => Ok(7),
                    Some(_) => Err(Denied::Taken),
                });
                (first.is_ok(), second.is_ok(), third.is_ok(), calls)
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("result.3 == 2", "result.3 == 1"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn only_direct_returned_contract_errors_constrain_try_update() {
    for (body, expected) in [
        ("if b { Ok(1) } else { Err(Denied::Paused) }", ""),
        ("{ let _=Err(Denied::Paused); Ok(1) }", "specify the Result"),
        (
            "{ if b { Err(Denied::Paused); } Ok(1) }",
            "specify the Result",
        ),
        (
            "{ let f=||Err(Denied::Paused); Ok(1) }",
            "specify the Result",
        ),
        ("Err(Status::Paused)", "specify the Result"),
        ("Err(Denied::Missing)", "specify the Result"),
        ("Err(other)", "specify the Result"),
        (
            "if b { Err(Denied::Paused) } else { Err(Other::Busy) }",
            "expected Named",
        ),
    ] {
        let source = format!(
            "#[contracterror] enum Denied{{Paused=3}}
             #[contracterror] enum Other{{Busy=5}}
             #[contracttype] enum Status{{Paused=2}}
             #[contractimpl] impl Test {{
                pub fn run(e:Env,b:bool) {{
                   e.storage().temporary().try_update::<_,u32,_>(&2u32, |_| {body});
                }}
             }}"
        );
        if expected.is_empty() {
            compile_unverified(&contract(&source)).unwrap();
        } else {
            let reason = error(&source);
            assert!(reason.contains(expected), "{body}: {reason}");
        }
    }
}

#[test]
fn local_ok_error_serializes_as_a_present_failure_for_the_next_update() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn refresh(e: Env) -> bool
                reads { persistent[8u32] } modifies { persistent[8u32] }
                ensures { result }
            {
                let s=e.storage().persistent();
                s.remove(&8u32);
                let first = s.update::<_,Result<Val, Error>>(&8u32, |_| {
                    Ok(Error::from_contract_error(4).to_val())
                });
                let read:Option<Result<Val, Error>> = s.get(&8u32);
                let second=s.try_update::<_,Result<Val, Error>,u32>(&8u32, |v| {
                    if v.unwrap().is_err() { Ok(Ok(Val::from_void().to_val())) } else { Err(3) }
                });
                first.is_ok() && read.unwrap().is_err() && second.unwrap().is_ok()
            }
        }"#;
    model(source);
    let failure =
        crate::rejected(&source.replace("read.unwrap().is_err()", "read.unwrap().is_ok()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn explicit_borrowed_key_types_keep_slice_bounds_and_other_fields_typed() {
    let source = r#"
        #[contracterror] enum Denied { Paused=4 }
        #[contractimpl] impl Test {
            pub fn patch(e: Env, key: BytesN<4>, n: u32) -> bool
                reads { instance["Hi"], persistent[key], temporary[("Hi",(key,2u32))] }
                modifies { instance["Hi"], persistent[key], temporary[("Hi",(key,2u32))] }
                ensures { result && temporary[("Hi",(key,2u32))] == Some(n) }
            {
                let i=e.storage().instance();
                let p=e.storage().persistent();
                let s=e.storage().temporary();
                let bytes=key.to_array();
                let raw=&bytes[..];
                let label="Hi";
                i.update::<&str,u32>(&label, |_| n);
                p.set::<&[u8],u32>(&raw,&n);
                let saved=s.try_update::<(&str,(&[u8],u32)),u32,_>(
                    &("Hi",(&bytes[..],2)), |old| {
                        if old.is_none() { Ok(n) } else { Err(Denied::Paused) }
                    });
                let named=(label,(raw,2u32));
                if saved.is_err() {
                    s.update::<(&str,(&[u8],u32)),u32>(&named, |_| n);
                }
                i.get::<&str,u32>(&"Hi").unwrap()==n
                    && p.get::<&[u8],u32>(&raw).unwrap()==n
                    && s.has::<(&str,(&[u8],u32))>(&named)
                    && s.get::<(&str,(&[u8],u32)),u32>(&named).unwrap()==n
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("== Some(n)", "== Some(0)"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn borrowed_key_annotations_do_not_change_unrelated_argument_types() {
    for (call, expected) in [
        ("s.has::<&[u32]>(&bad)", "must be &str or &[u8]"),
        ("s.has::<&[u8]>(&bad)", "storage key expected &[u8]"),
        ("s.get::<&str,u32>(&good)", "storage key expected &str"),
        (
            "s.update::<(&str,u32),u32>(&key, |_| 0)",
            "storage key expected",
        ),
        (
            "s.has::<(&str,u32)>(&(\"x\",))",
            "storage key tuple expects",
        ),
        ("s.has::<&mut str>(&name)", "unsupported"),
        ("s.has::<(&str,u32)>(&(\"x\",true))", "expected U32"),
        ("s.get::<u32,&str>(&1u32)", "unsupported"),
    ] {
        let source = format!(
            "#[contractimpl] impl Test{{pub fn bad(e:Env){{let s=e.storage().instance();
              let words=[1u32,2];let bad=&words[..];let bytes=[1u8,2];let good=&bytes[..];
              let name=\"x\";let key=(\"x\",true);{call};}}}}"
        );
        let reason = error(&source);
        assert!(reason.contains(expected), "{call}: {reason}");
    }
}

#[test]
fn a_typed_helper_and_inferred_closure_observe_the_same_optional_wire_value() {
    let source = r#"
        fn fresh(old:Option<Option<Val>>)->Option<Val> {
            match old { None=>Some(Val::from_void().to_val()), Some(_)=>None }
        }
        #[contractimpl] impl Test {
            pub fn inspect(e:Env) -> bool
                reads { instance[1u32] } modifies { instance[1u32] }
                ensures { result }
            {
                let s=e.storage().instance();
                s.remove(&1u32);
                let first=s.update(&1u32,fresh);
                let second=s.update::<_,_>(&1u32, |old| old.unwrap_or(Some(Val::from_void().to_val())));
                first.is_some() && second.is_none() && s.has(&1u32)
            }
        }"#;
    model(source);
    let failure = crate::rejected(&source.replace("second.is_none()", "second.is_some()"));
    assert!(failure.contains("ensures"), "{failure}");
}
