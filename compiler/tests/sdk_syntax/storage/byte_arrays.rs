//! Local fixed arrays and BytesN use the same SDK byte payload. Only
//! the latter is an admissible public type.
use super::*;

#[test]
fn array_keys_and_values_share_bytesn_storage_and_checked_proof_terms() {
    for store in ["temporary", "persistent", "instance"] {
        let source = r#"
            type Row = [u8; 4];
            #[contractimpl] impl Test {
                pub fn run(e:Env,key:BytesN<2>,value:BytesN<4>)->BytesN<4>
                    reads { STORE[key] } modifies { STORE[key] }
                    ensures { result == value && STORE[key] == Some(value) }
                {
                    let p = e.storage().STORE();
                    let k = key.to_array();
                    p.set::<[u8;2],Row>(&k,&value.to_array());
                    let first:Option<Row> = p.get(&key);
                    let bytes = first.unwrap();
                    p.set(&key,&bytes);
                    p.get::<[u8;2],BytesN<4>>(&k).unwrap()
                }
            }"#
        .replace("STORE", store);
        model(&source);
        for wrong in [
            source.replace("result == value", "result != value"),
            source.replace("p.set(&key,&bytes)", "p.set(&key,&[0u8;4])"),
        ] {
            assert!(rejected(&wrong).contains("Verification failed"), "{wrong}");
        }
    }
}

#[test]
fn typed_reads_keep_the_array_after_unwrap_and_eager_defaults() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn run(e:Env)->u32
            reads {persistent[1u32]} modifies {persistent[1u32]}
            ensures {result == 6}
        {
            let p=e.storage().persistent();
            p.remove(&1u32);
            let empty=p.get::<_,[u8;4]>(&1u32).unwrap_or_default();
            p.set(&1u32,&[1u8,2,3,4]);
            let saved=p.get::<_,[u8;4]>(&1u32).unwrap_or({
                p.set(&1u32,&[5u8;4]);
                [9u8;4]
            });
            let last=p.get::<_,[u8;4]>(&1u32).unwrap();
            (empty[0] as u32)+(saved[0] as u32)+(last[0] as u32)
        }
    }"#,
    );
}

#[test]
fn storage_callbacks_use_local_arrays_and_only_commit_the_successful_result() {
    let source = r#"
        #[contracterror] enum Stop { Denied=1 }
        #[contractimpl] impl Test {
            pub fn run(e:Env,ok:bool)->bool
                reads { instance[7u32] } modifies { instance[7u32] }
                ensures { result == ok }
            {
                let p=e.storage().instance();
                p.update(&7u32,|old:Option<[u8;4]>| old.unwrap_or([0u8;4]));
                let r=p.try_update::<_,[u8;4],Stop>(&7u32, |old| {
                    if ok { Ok(old.unwrap()) } else { Err(Stop::Denied) }
                });
                r.is_ok()
            }
        }"#;
    model(source);
    assert!(
        rejected(&source.replace("result == ok", "result != ok")).contains("Verification failed")
    );
}

#[test]
fn a_nested_lookup_retains_the_exact_inner_payload_when_either_view_writes() {
    let source = r#"
        type Row = [u8; 4];
        #[contractimpl] impl Test {
            pub fn run(e:Env,value:BytesN<4>)->BytesN<4>
                reads { persistent[3u32] } modifies { persistent[3u32] }
                ensures { result == value }
            {
                let p=e.storage().persistent();
                p.set(&3u32,&Some(value.clone()));
                let got:Option<Option<Row>>=p.get(&3u32);
                let data=got.unwrap().unwrap();
                p.set(&3u32,&Some(data));
                p.get::<_,Option<BytesN<4>>>(&3u32).unwrap().unwrap()
            }
        }"#;
    model(source);
    for wrong in [
        source.replace("result == value", "result != value"),
        source.replace("Some(data)", "Some([7u8;4])"),
    ] {
        assert!(rejected(&wrong).contains("Verification failed"), "{wrong}");
    }
}

#[test]
fn optional_payloads_distinguish_an_absent_key_from_a_stored_none_through_update() {
    let source = r#"
        #[contracterror] enum Stop { Denied=4 }
        #[contractimpl] impl Test {
            pub fn run(e:Env,ok:bool)->(bool,bool,bool,bool,bool)
                reads { instance[7u32] } modifies { instance[7u32] }
                ensures { result.0 && result.1 && result.2 }
                ensures { result.3 == ok && result.4 == ok }
            {
                let p=e.storage().instance();
                p.remove(&7u32);
                let missing=p.get::<_,Option<[u8;4]>>(&7u32).is_none();
                let empty:Option<[u8;4]>=None;
                p.set(&7u32,&empty);
                let read=p.get::<_,Option<[u8;4]>>(&7u32).unwrap();
                let changed=p.update(&7u32,|old:Option<Option<[u8;4]>>| {
                    if old.is_some_and(|row|row.is_none()) { Some([9u8;4]) } else { None }
                });
                let answer=p.try_update::<_,Option<[u8;4]>,Stop>(&7u32, |old| {
                    if ok && old.is_some_and(|row|row.is_some()) { Ok(None) } else { Err(Stop::Denied) }
                });
                let last=p.get::<_,Option<[u8;4]>>(&7u32).unwrap_or(Some([0u8;4]));
                (missing,read.is_none(),changed.is_some(),answer.is_ok(),last.is_none())
            }
        }"#;
    model(source);
    for (claim, wrong) in [
        ("result.0", "!result.0"),
        ("result.1", "!result.1"),
        ("result.2", "!result.2"),
        ("result.4 == ok", "result.4 != ok"),
    ] {
        assert!(
            rejected(&source.replace(claim, wrong)).contains("Verification failed"),
            "{wrong}"
        );
    }
}

#[test]
fn only_byte_arrays_of_the_exact_declared_width_are_admitted_locally() {
    let run = |body: &str| {
        format!(
            "#[contractimpl] impl Test {{ pub fn run(e:Env) {{
        let p=e.storage().temporary(); {body}
    }} }}"
        )
    };
    for source in [
        "p.set(&1u32,&[1u32,2]);",
        "let a=p.get::<_,[i8;2]>(&1u32);",
        "p.update::<_,[u32;4]>(&1u32,|_|[0u32;4]);",
        "p.set::<_,[u8;4]>(&1u32,&[1u8,2]);",
        "let a:Option<[u8;2]>=p.get::<_,[u8;4]>(&1u32);",
        "let a:Option<Option<[u8;2]>>=p.get::<_,Option<[u8;4]>>(&1u32);",
        "p.set::<_,Option<[u8;4]>>(&1u32,&Some([1u8,2]));",
        "let a=p.get::<_,Option<[u32;2]>>(&1u32);",
    ] {
        let why = error(&run(source));
        assert!(
            why.contains("fixed arrays") || why.contains("expected"),
            "{source}: {why}"
        );
    }
    for n in [0, 4, 33] {
        compile_unverified(&contract(&run(&format!(
            "p.set(&1u32,&[0u8;{n}]); let data=p.get::<_,[u8;{n}]>(&1u32);"
        ))))
        .unwrap();
    }
    for source in [
        "pub fn f(e:Env)->[u8;4] {e.storage().instance().get(&7u32).unwrap()}",
        "pub fn f(e:Env,key:[u8;2]) {e.storage().instance().remove(&key);}",
        "pub fn f(e:Env)->Option<[u8;4]> {e.storage().temporary().get(&7u32).unwrap()}",
        "pub fn f(e:Env,tag:String)->bool {e.executable_refs().get::<_,[u8;32]>(&tag).is_some()}",
    ] {
        let why = error(&format!("#[contractimpl] impl Test {{ {source} }}"));
        assert!(why.contains("fixed arrays"), "{why}");
    }
}
