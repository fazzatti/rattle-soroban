//! A local SDK lookup tests membership independently of the wire value.
use crate::{model, proof_error};

#[test]
fn presence_guests_preserve_the_interface_and_reject_an_inverted_lookup_claim() {
    use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
    let source = include_str!("../parity/presence/contract.rt");
    let reference = &*crate::plain(include_str!("../parity/presence/contract.rt"));
    let body = source
        .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
        .unwrap();
    model(body);
    let bad = proof_error(&body.replace(
        "result.0 == (index < items.len())",
        "result.0 == (index >= items.len())",
    ));
    assert!(bad.contains("ensures"), "{bad}");
    let output = compile_unverified(source).unwrap();
    assert_eq!(output.wasm, compile_unverified(reference).unwrap().wasm);
    let metadata = inspect_sdk_wasm(&output.wasm).unwrap();
    // Internal records and their Rust-only tags must stay out of the ABI.
    assert_eq!(metadata.specification.len(), 16);
    assert_eq!(metadata.functions.len(), 16);
}

#[test]
fn boxed_void_and_a_missing_index_have_opposite_local_discriminants() {
    let source = r#"
        #[contract]pub fn run()->bool ensures{result}{
            let v:Vec<Val>=vec![().to_val()];
            let first=v.get(0);
            let next=v.get(1);
            first.is_some() && first.unwrap().is_void() && next.is_none()
                && v.try_last().unwrap().is_some() && v.try_get(1).unwrap().is_none()
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("first.is_some()", "first.is_none()"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn a_local_option_can_be_copied_from_a_wire_argument_without_exposing_the_pair() {
    model(
        r#"
        #[contract]pub fn run(wire:Option<Val>)->bool
        ensures{result==wire.is_some()}{
            let copied:Option<Val>=wire;
            copied.is_some()
        }
    "#,
    );
    let err = proof_error(
        r#"
        #[contract]pub fn run()->Option<Val> ensures{result.is_some()}{
            let items:Vec<Val>=vec![().to_val()];
            let local=items.get(0);
            local
        }
    "#,
    );
    assert!(err.contains("No successful execution"), "{err}");
}

#[test]
fn storage_evaluates_nonconstant_defaults_after_the_lookup_even_when_void_is_present() {
    let source = r#"
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
            pub fn run(env:Env,key:u32)->bool
            reads { temporary[key] } modifies { temporary[key] }
            ensures { result && temporary[key].is_none() }{
                let store=env.storage().temporary();
                store.set(&key,&().to_val());
                let before=store.get::<_,Val>(&key).unwrap();
                let found=store.get::<_,Val>(&key).unwrap_or({
                    store.remove(&key);
                    1u32.to_val()
                });
                before.is_void() && found.is_void() && !store.has(&key)
            }
        }
    "#;
    model(source);
    let bad = proof_error(&source.replace("found.is_void()", "!found.is_void()"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn nested_absence_is_a_stored_value_for_updates_and_reads() {
    model(
        r#"
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
            pub fn run(env:Env,k:u32)->bool
            reads {persistent[k]} modifies {persistent[k]}
            ensures { result && persistent[k].is_some() }{
                let s=env.storage().persistent();
                s.set(&k,&None::<u32>);
                let entry:Option<Option<u32>>=s.get(&k);
                let was_present=matches!(entry,Some(None));
                let changed=s.update(&k,|old:Option<Option<u32>>| match old {
                    Some(None)=>Some(9u32),
                    _=>None,
                });
                was_present && changed==Some(9u32) && s.get::<_,Option<u32>>(&k).unwrap()==Some(9u32)
            }
        }
    "#,
    );
}

#[test]
fn missing_and_present_map_entries_use_the_key_once_per_observation() {
    model(
        r#"
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
        pub fn run(env:Env,k:u32)->bool ensures{result}{
            let mut m:Map<u32,Val>=Map::new(&env);
            m.set(k,().to_val());
            let mut reads=0u32;
            let first=m.get({reads+=1;k});
            let second=m.try_get({reads+=1;k});
            m.remove(k);
            let gone=m.try_get(k);
            first.unwrap().is_void() && second.unwrap().is_some()
                && gone.unwrap().is_none() && reads==2
        }
        }
    "#,
    );
}

#[test]
fn a_checked_nested_payload_is_decoded_only_on_the_success_arm() {
    let source = r#"
        #[contract] pub fn read(k:u32)->bool ensures{result}{
            let values:Vec<Option<u32>>=vec![None,Some(k)];
            let prices:Map<u32,Option<u32>>=map![(k,Some(k))];
            let first=values.try_get(0);
            let second=values.try_get(1);
            let last=prices.try_get(k);
            matches!(first,Ok(Some(None))) &&
            matches!(second,Ok(Some(Some(v))) if v==k) &&
            matches!(last,Ok(Some(Some(v))) if v==k)
        }
    "#;
    model(source);
    let bad = proof_error(&source.replace("if v==k", "if v!=k"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn inferred_element_from_a_wire_vector_decodes_optional_record_fields() {
    model(
        r#"#[contracttype] pub struct Entry { pub tag:Option<Val> }
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn has(input:Vec<Entry>)->bool
                reads {}
                traps_if { input.is_empty() }
                ensures { result == input.get_unchecked(0).tag.is_some() }
            {
                let row = input.get_unchecked(0);
                row.tag.is_some()
            }
        }
    "#,
    );
}
