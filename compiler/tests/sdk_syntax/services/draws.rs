use crate::{error, model, rejected};

#[test]
fn associated_and_qualified_draws_keep_explicit_owners_and_lengths() {
    model(
        r#"
        use soroban_sdk::prng::{Gen, GenRange, GenLen, ToShuffled};
        #[contractimpl] impl Test {
            pub fn compact(e:Env, xs:Vec<u32>)->(BytesN<7>, Bytes,Vec<u32>,u64)
                reads {}
                ensures {result.0.len()==7 && result.1.len()==3 && result.2.len()==xs.len() && result.3==7}
            {
                let g=e.prng();
                let tail: <u64 as soroban_sdk::prng::GenRange>::RangeBound=7u64;
                (BytesN::<7>::gen(&g), Bytes::gen_len(&g,3),ToShuffled::to_shuffled(&xs,&g),
                    <u64 as soroban_sdk::prng::GenRange>::gen_range(&g,7..=tail))
            }
        }"#,
    );
}

#[test]
fn qualified_generators_and_named_associated_types_use_the_host_stream() {
    model(
        r#"
        use soroban_sdk::prng::{Prng,Gen,GenRange,GenLen,Fill,Shuffle,ToShuffled};
        #[contractimpl] impl Test {
            pub fn draws(e: Env, n:u32, xs:Vec<u32>)->(Bytes,BytesN<4>,u64,Vec<u32>)
                reads {}
                ensures {result.0.len()==n && result.1.len()==4 && result.2==17 && result.3.len()==xs.len()}
            {
                let rng:Prng=e.prng();
                let width:<Bytes as GenLen>::Len=n;
                let bound:<u64 as GenRange>::RangeBound=17u64;
                let raw=<Bytes as GenLen>::gen_len(&rng,width);
                let mut fixed=<BytesN<4> as Gen>::gen(&rng);
                <BytesN<4> as Fill>::fill(&mut fixed,&rng);
                let draw=<u64 as GenRange>::gen_range(&rng,bound..=bound);
                let mut copy:<Vec<u32> as ToShuffled>::Shuffled=<Vec<u32> as ToShuffled>::to_shuffled(&xs,&rng);
                <Vec<u32> as Shuffle>::shuffle(&mut copy,&rng);
                (raw,fixed,draw,copy)
            }
        }"#,
    );
}

#[test]
fn tuple_bounds_are_evaluated_once_in_order_before_conversion() {
    let body = r#"
        use core::ops::Bound::{Excluded, Included, Unbounded};
        use soroban_sdk::prng::{Prng,GenRange};
        #[contractimpl] impl Test {
            pub fn one(e:Env) -> (u64,u64,u64,u64,u32)
                reads {}
                ensures {result.0==7 && result.1==0 && result.2==9 && result.3==u64::MAX && result.4==2}
            {
                let rng: &Prng=&e.prng();
                let mut calls=0u32;
                let a = Prng::gen_range::<u64>(rng,(
                    Excluded({calls+=1;6u64}),
                    Included({assert!(calls==1);calls+=1;7u64})
                ));
                let b = GenRange::gen_range(rng,(Unbounded,Excluded(1u64)));
                let c = <u64 as GenRange>::gen_range(rng,(Included(9u64),Excluded(10u64)));
                let d = rng.gen_range::<u64>((Included(u64::MAX),Unbounded));
                (a,b,c,d,calls)
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("result.0==7", "result.0==6")).contains("ensures"));
}

#[test]
fn endpoint_overflow_and_underflow_trap_before_sampling() {
    model(
        r#"
        use core::ops::Bound::{Included,Excluded};
        #[contractimpl] impl Test {
            pub fn after(e: Env,n:u64)->u64
                reads {} requires { n < u64::MAX } traps_if { n == u64::MAX }
                ensures {result>n}
            {e.prng().gen_range::<u64>((Excluded(n),Included(u64::MAX)))}
            pub fn before(e:Env,n:u64)->u64
                reads {} requires { n>0 } traps_if { n==0 }
                ensures {result<n}
            {e.prng().gen_range::<u64>((Included(0u64),Excluded(n)))}
        }"#,
    );
}

#[test]
fn named_ranges_use_current_inclusive_and_exclusive_endpoints() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn named(e:Env)->(u64,u64,u64)
                reads {} ensures {result.0==11 && result.1==8 && result.2==0}
            {
                let mut r=10u64..=11u64;
                let _=r.next();
                let left=8u64..9u64;
                let from_zero=..1u64;
                (e.prng().gen_range(r),e.prng().gen_range(left),e.prng().gen_range(from_zero))
            }
        }"#;
    model(body);
    assert!(error(&body.replace("gen_range(left)", "gen_range(r)")).contains("already been moved"));
}

#[test]
fn taking_the_last_item_excludes_the_saved_inclusive_end() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn remaining(e:Env,consume:bool) -> u64
                reads {}
                requires { !consume }
                traps_if { consume }
                ensures {result==9}
            {
                let mut r=9u64..=9u64;
                if consume {let _=r.next();}
                e.prng().gen_range(r)
            }
            pub fn tail(e:Env)->u64
                reads {} ensures {result==u64::MAX}
            {
                let r=u64::MAX..;
                e.prng().gen_range(r)
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("if consume", "if !consume"));
    assert!(failure.contains("No successful execution"), "{failure}");
    let failure = rejected(&body.replace("if consume", "if false"));
    assert!(failure.contains("traps_if"), "{failure}");
}

#[test]
fn invalid_service_types_and_bounds_are_rejected() {
    for (expr, why) in [
        ("<u32 as GenRange>::gen_range(&e.prng(),0..9)", "PRNG"),
        (
            "<Bytes as GenLen>::gen_len::<u64>(&e.prng(),8)",
            "type arguments",
        ),
        ("<u64 as Gen>::gen(&e.ledger())", "PRNG"),
        ("e.prng().gen_range::<u64>((true,false))", "Included"),
        ("e.prng().gen_range::<u64>(r)", "u64 endpoints"),
    ] {
        let msg=error(&format!("use soroban_sdk::prng::*; #[contractimpl] impl Test {{pub fn bad(e:Env) {{let r=0u32..4u32; let _={expr};}}}}"));
        assert!(msg.contains(why), "{expr}: {msg}");
    }
}
