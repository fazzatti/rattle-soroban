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
fn passing_a_named_callback_is_rejected() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env){ e.storage().instance().update(&1u32, callback); }}").contains("inline closure"));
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
fn update_cannot_return_out_of_the_enclosing_method() {
    assert!(error("#[contractimpl] impl Test { pub fn f(e:Env, b:bool)->u32 { e.storage().instance().update(&1u32, |v| {if b { return 9; } 0}) }}").contains("finish an update closure"));
}

#[test]
fn an_early_exit_inside_an_update_loop_never_becomes_a_contract_return() {
    let msg=error("#[contractimpl] impl Test {pub fn bump(e:Env,b:bool)->u32{e.storage().instance().update(&1,|v|{while b {return 2;} 0})}}");
    assert!(msg.contains("finish an update closure"), "{msg}");
}
