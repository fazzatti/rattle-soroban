//! Hash has the same host word as BytesN but a different SDK API.
use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

fn example(body: &str) -> String {
    format!(
        r#"
        use soroban_sdk::crypto::Hash;
        use soroban_sdk::deploy::Deployer;
        type Digest=Hash<32>;
        fn consume(h:Hash<32>)->BytesN<32>{{h.to_bytes()}}
        #[contractimpl] impl Test {{
            pub fn inspect(e:Env,msg:Bytes,raw:BytesN<32>) {{
                let h=e.crypto().sha256(&msg);
                {body}
            }}
        }}"#
    )
}

fn accept(body: &str) {
    compile_unverified(&contract(&example(body))).unwrap_or_else(|e| panic!("{body}: {e}"));
}

#[test]
fn inferred_hash_and_explicit_width_share_the_checked_sdk_conversion() {
    model(
        r#"
        fn pack<A:IntoVal<Env,BytesN<N>>,const N:usize>(e:&Env,key:A)->BytesN<N>{
            key.into_val(e)
        }
        #[contractimpl] impl Test {
            pub fn fingerprint(e:Env,msg:Bytes)->BytesN<32>
                reads {} ensures { result==old(e.crypto().sha256(&msg).to_bytes()) }
            {
                let digest=e.crypto().sha256(&msg);
                pack::<_,32>(&e,digest)
            }
            pub fn typed(e:Env,src:BytesN<32>)->BytesN<32>
                reads {} ensures { result==src }
            {
                pack::<BytesN<32>,32>(&e,src)
            }
        }
    "#,
    );
}

#[test]
fn explicit_hash_conversions_leave_a_fixed_byte_receiver() {
    for expr in [
        "h.to_bytes()",
        "Hash::<32>::to_bytes(&h)",
        "BytesN::from(h)",
        "BytesN::<32>::from(h)",
        "<Hash<32> as Into<BytesN<32>>>::into(h)",
        "<BytesN<32> as From<Digest>>::from(h)",
        "IntoVal::<Env,BytesN<32>>::into_val(&h,&e)",
        "<Hash<32> as IntoVal<Env,BytesN<32>>>::into_val(&h,&e)",
        "consume(h)",
    ] {
        accept(&format!(
            "let b={expr};let _=BytesN::<32>::len(&b);e.deployer().upload_contract_wasm(b);"
        ));
    }
    for body in [
        "let x:BytesN<32>=h.into(); let _=BytesN::to_bytes(&x);",
        "let x:BytesN<32>=h.into_val(&e); let _=BytesN::len(&x);",
        "let b:Bytes=Bytes::from(h); e.deployer().with_stellar_asset(b).deployed_address();",
        "let bytes:[u8;32]=h.into(); e.deployer().upload_contract_wasm(bytes);",
        "let bytes:[u8;32]=<[u8;32] as TryFrom<Digest>>::try_from(h).unwrap();",
        "let bytes:Val=h.into_val(&e);",
        "let word=<Hash<32> as IntoVal<Env,Val>>::into_val(&h,&e);",
        "let word=<&BytesN<32> as IntoVal<Env,Val>>::into_val(&&raw,&e);",
        "let view:&Digest=&h; let _=Hash::to_bytes(view);",
        "let mut k:Digest=e.crypto().keccak256(&msg); let b=k.to_bytes(); let _=BytesN::len(&b);",
        "Deployer::with_current_contract(&e.deployer(),h).deployed_address();",
        "Deployer::upload_contract_wasm(&e.deployer(),h.to_bytes());",
    ] {
        accept(body);
    }
}

#[test]
fn reinterpreting_a_hash_as_an_sdk_byte_value_does_not_restore_its_origin() {
    for (body,why) in [
        ("let d:Digest=raw;","requires a digest"),
        ("let d:&Digest=h;","match the borrow"),
        ("let d:Digest=&h;","match the borrow"),
        ("let _=consume(h.to_bytes());","expects a digest"),
        ("let _=consume(BytesN::<32>::from(h));","expects a digest"),
        ("let a=h.to_array();let b:BytesN<32>=a.into_val(&e); let _=consume(b);","expects a digest"),
        ("let _=consume(h.to_array().into_val(&e));","expects a digest"),
        ("let b:BytesN<32>=h.into_val(&e);let _=Hash::to_bytes(&b);","wrong SDK receiver"),
        ("let b:Bytes=h.into_val(&e);","Hash<32> implements IntoVal"),
        ("let b=<BytesN<32> as FromVal<Env,Hash<32>>>::from_val(&e,&h);","Hash<32> implements IntoVal"),
        ("let b:Val=h.into();","Hash::to_val"),
        ("let b:Bytes=Bytes::from(&h);","no owned byte conversion"),
        ("let a:[u8;32]=From::from(h);","use .into()"),
        ("let a:[u8;31]=h.into();","expected"),
        ("let b=<Hash<32> as Into<Bytes>>::into(raw);","declared Hash<32>"),
        ("let b=<BytesN<32> as Into<Bytes>>::into(h);","declared Hash<32>"),
        ("let b=<Digest as IntoVal<Env,BytesN<32>>>::into_val(&raw,&e);","declared Hash<32>"),
        ("let b=<BytesN<32> as IntoVal<Env,BytesN<32>>>::into_val(&h,&e);","declared Hash<32>"),
        ("let b=<&Hash<32> as IntoVal<Env,Val>>::into_val(&&h,&e);","no conversion from this reference"),
        ("let b=<&Digest as IntoVal<Env,BytesN<32>>>::into_val(&&h,&e);","no conversion from this reference"),
        ("e.deployer().upload_contract_wasm(h);","Convert Hash<32>"),
        ("Deployer::with_stellar_asset(&e.deployer(),e.crypto().keccak256(&msg)).deployed_address();","Convert Hash<32>"),
    ]{
        let msg=error(&example(body));
        assert!(msg.contains(why),"{body}: {msg}");
    }
}

#[test]
fn every_private_hash_return_path_must_have_a_source() {
    let src = r#"
        use soroban_sdk::crypto::Hash;
        type Digest=Hash<32>;
        fn select(e:&Env,msg:&Bytes,raw:BytesN<32>,first:bool)->Digest{
            if first {return e.crypto().sha256(msg);}
            e.crypto().keccak256(msg)
        }
        fn relay(value:Hash<32>)->Hash<32>{value}
        #[contractimpl] impl Test {
            pub fn inspect(e:Env,msg:Bytes,b:BytesN<32>,first:bool)->u32
                reads {} ensures {result==32}
            {
                let digest:Hash<32>=select(&e,&msg,b,first);
                let retained:Digest=relay(digest);
                let bytes=Hash::to_bytes(&retained);
                BytesN::<32>::len(&bytes)
            }
        }"#;
    model(src);
    // An inner helper's explicit return cannot jump out of its caller.
    let nested = src.replace("{value}", "{return value;}").replace(
        "return e.crypto().sha256(msg);",
        "return relay(e.crypto().sha256(msg));",
    );
    model(&nested);
    for branch in ["e.crypto().sha256(msg)", "e.crypto().keccak256(msg)"] {
        let failure = error(&src.replace(branch, "raw"));
        assert!(failure.contains("must return a digest"), "{failure}");
    }
    let direct = error(&src.replace("{value}", "{value.to_bytes()}"));
    assert!(direct.contains("relay must return a digest"), "{direct}");
    accept("let d:Digest=if raw.is_empty(){h}else{e.crypto().keccak256(&msg)};let _=consume(d);");
    let mixed = error(&example("let d:Digest=if raw.is_empty(){h}else{raw};"));
    assert!(mixed.contains("requires a digest"), "{mixed}");
}

#[test]
fn generic_deployment_helpers_check_digest_bounds_before_specialization() {
    let src = r#"
        type Salt=BytesN<32>;
        fn probe<T:IntoVal<Env,Salt>>(e:&Env,t:T)->Address{
            e.deployer().with_current_contract(t).deployed_address()
        }
        fn publish<T:IntoVal<Env,Bytes>>(e:&Env,t:T)->BytesN<32>{
            e.deployer().upload_contract_wasm(t)
        }
        fn ignore<T:IntoVal<Env,Val>>(_t:&T)->bool{true}
        #[contractimpl] impl Test {
            pub fn sample(e:Env,b:Bytes)->(Address,BytesN<32>,bool){
                let h=e.crypto().sha256(&b);
                (probe(&e,h.clone()),publish(&e,h.to_bytes()),ignore(&h))
            }
        }"#;
    compile_unverified(&contract(src)).unwrap();
    for bad in [
        src.replace("h.to_bytes()", "h.clone()"),
        src.replace("T:IntoVal<Env,Val>", "T:TryIntoVal<Env,Val>"),
        src.replace("T:IntoVal<Env,Val>", "T:FromVal<Env,Val>"),
        src.replace("T:IntoVal<Env,Val>", "T:IntoVal<Env,Bytes>"),
    ] {
        let failure = error(&bad);
        assert!(failure.contains("Hash<32> does not implement"), "{failure}");
    }
}

#[test]
fn mutable_hashes_retain_their_origin_only_across_digest_writes() {
    let src = r#"
        use soroban_sdk::crypto::Hash;
        fn update(e:&Env,mut d:Hash<32>,msg:&Bytes,change:bool)->Hash<32>{
            if change { d=e.crypto().keccak256(msg); }
            d
        }
        fn view(h:&Hash<32>)->BytesN<32>{h.to_bytes()}
        #[contractimpl] impl Test {
            pub fn sample(e:Env,b:Bytes,change:bool)->u32
                reads {} ensures { result==32 }
            {
                let mut d=e.crypto().sha256(&b);
                d=update(&e,d,&b,change);
                view(&d).len()
            }
        }"#;
    model(src);
    for write in ["d=d.to_bytes()", "d=d.to_bytes();return d"] {
        let bad = error(&src.replace("d=e.crypto().keccak256(msg)", write));
        assert!(
            bad.contains("assignment to Hash<32> expects a digest"),
            "{bad}"
        );
    }
    let signature = example(
        "let mut d=h; d=e.crypto().keccak256(&msg); let _=e.crypto().secp256k1_recover(&d,&sig,0);",
    )
    .replace("raw:BytesN<32>", "raw:BytesN<32>,sig:BytesN<64>");
    compile_unverified(&contract(&signature)).unwrap();
    accept("let mut d:Digest=h; d=if msg.is_empty(){d}else{e.crypto().keccak256(&msg)};let _=consume(d);");
    accept("let mut b=h.to_bytes(); b=raw; let _=BytesN::len(&b);");
    for stmt in [
        "d=raw;",
        "if msg.is_empty(){d=raw;}",
        "d={d=raw;e.crypto().sha256(&msg)};",
        "d=if msg.is_empty(){h.clone()}else{raw};",
        "d=BytesN::from(d);",
        "let p=&mut d; *p=raw;",
    ] {
        let bad = error(&example(&format!("let mut d=h.clone();{stmt}")));
        assert!(
            bad.contains("assignment to Hash<32> expects a digest"),
            "{stmt}: {bad}"
        );
    }
}

#[test]
fn explicit_and_inferred_codec_arguments_keep_hash_distinct_from_bytes() {
    let src = r#"
        use soroban_sdk::crypto::Hash;
        type Digest=Hash<32>;
        fn view<T:Clone+IntoVal<Env,BytesN<32>>>(e:&Env,t:&T)->BytesN<32>{
            let copy:T=t.clone();
            <T as IntoVal<Env,BytesN<32>>>::into_val(&copy,e)
        }
        fn first<T:IntoVal<Env,Val>>(a:T,_b:T)->T{a}
        fn consume(d:Hash<32>)->BytesN<32>{d.to_bytes()}
        #[contractimpl] impl Test {
            pub fn sample(e:Env,b:Bytes,raw:BytesN<32>)->(BytesN<32>,BytesN<32>,BytesN<32>){
                let h=e.crypto().sha256(&b);
                let a=view::<BytesN<32>>(&e,&raw);
                let b=view::<Digest>(&e,&h);
                let d=first::<Hash<32>>(h.clone(),h);
                (a,b,consume(d))
            }
        }"#;
    for spelling in ["::<Hash<32>>", "::<_>", ""] {
        compile_unverified(&contract(
            &src.replace("first::<Hash<32>>", &format!("first{spelling}")),
        ))
        .unwrap();
    }
    for bad in [
        src.replace("view::<Digest>", "view::<BytesN<32>>"),
        src.replace("view::<BytesN<32>>", "view::<Digest>"),
        src.replace("h.clone(),h", "h.clone(),raw"),
        src.replace("first::<Hash<32>>(h.clone(),h)", "first(raw,h)"),
    ] {
        let failure = error(&bad);
        assert!(failure.contains("must match every argument"), "{failure}");
    }
    let xdr = format!("use soroban_sdk::xdr::{{ToXdr,FromXdr}};{src}");
    compile_unverified(&contract(
        &xdr.replace("Clone+IntoVal", "Clone+ToXdr+IntoVal"),
    ))
    .unwrap();
    for bound in ["Eq", "FromXdr"] {
        let marker = error(&xdr.replace("Clone+IntoVal", &format!("Clone+{bound}+IntoVal")));
        assert!(
            marker.contains("does not implement the extra bounds"),
            "{marker}"
        );
    }
    for bad in [
        src.replace("(&e,&h)", "(&e,h)"),
        src.replace("h.clone(),h", "h.clone(),&h"),
    ] {
        let failure = error(&bad);
        assert!(failure.contains("match the Hash<32> borrow"), "{failure}");
    }
    let phantom = error(&src.replace(
        "a:T,_b:T)->T{a}",
        "a:BytesN<32>,_b:BytesN<32>)->BytesN<32>{a}",
    ));
    assert!(
        phantom.contains("requires a direct SDK conversion parameter"),
        "{phantom}"
    );
    let wrong = error(&src.replace(
        "let copy:T=t.clone();",
        "let copy:T=t.clone();e.deployer().upload_contract_wasm(copy.clone());",
    ));
    assert!(wrong.contains("Convert Hash<32>"), "{wrong}");
}
