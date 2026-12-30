//! Local PRNG impls use the existing guest stream and private record
//! evaluator. Only the seeded Rust/Wasm comparison fixes draw values.
use crate::{compile_unverified, error, model, rejected};

const GUEST: &str = include_str!("../host/tests/values/wire/prng_local.rt");

#[test]
fn local_prng_impls_use_sdk_imports_without_extra_exports() {
    let bytes = compile_unverified(GUEST).unwrap().wasm;
    let abi = rattle_soroban::inspect_sdk_wasm(&bytes).unwrap();
    assert_eq!(abi.functions.len(), 2);
    assert_eq!(abi.functions["sample"], 0);
    assert_eq!(abi.functions["generic"], 0);
    assert_eq!(abi.specification.len(), 2);
    for symbol in [
        "prng_reseed",
        "prng_u64_in_inclusive_range",
        "prng_bytes_new",
        "prng_vec_shuffle",
    ] {
        assert!(abi.imports.contains(symbol), "{symbol}");
    }
}

fn verify(body: &str, truth: &str, lie: &str) {
    model(body);
    assert!(body.contains(truth));
    let reason = rejected(&body.replace(truth, lie));
    assert!(reason.contains("ensures"), "{reason}");
}

#[test]
fn generic_helpers_select_builtin_prng_traits_without_local_implementations() {
    // Keep this source independent of all impl declarations. In particular,
    // the existence of another local implementation cannot register the
    // built-in associated types or change the meaning of these bounds.
    let source = r#"
        use soroban_sdk::prng::{Prng,Gen,Fill,GenLen,GenRange,Shuffle,ToShuffled};
        fn make<T:Gen>(p:&Prng)->T { p.gen::<T>() }
        fn refill<T:Fill>(p:&Prng,v:&mut T) { p.fill(v); }
        fn sized<T:GenLen>(p:&Prng,n:T::Len)->T { p.gen_len::<T>(n) }
        fn fixed<T:GenLen<Len=u32>>(p:&Prng,n:u32)->T { T::gen_len(p,n) }
        fn between<T:GenRange>(p:&Prng,lo:T::RangeBound,hi:<T as GenRange>::RangeBound)->T {
            p.gen_range::<T>(lo..=hi)
        }
        fn shuffled<T:ToShuffled>(p:&Prng,v:&T)->T::Shuffled {
            ToShuffled::to_shuffled(v,p)
        }
        fn reorder<T:Shuffle>(p:&Prng,v:&mut T) { p.shuffle(v); }
        #[contractimpl] impl Test {
            pub fn builtins(e:Env,n:u32,xs:Vec<u32>)->(BytesN<7>,Bytes,Bytes,u64,Vec<u32>,Vec<u32>,u32)
                reads {}
                ensures {result.0.len()==7 && result.1.len()==n && result.2.len()==4}
                ensures {result.3==23 && result.4.len()==xs.len() && result.5.len()==xs.len()}
                ensures {result.6==3}
            {
                let p=e.prng();
                let mut bytes=make::<BytesN<7>>(&p);
                refill(&p,&mut bytes);
                let mut a=sized::<Bytes>(&p,n);
                refill(&p,&mut a);
                let b=fixed::<Bytes>(&p,4);
                let draw=between::<u64>(&p,23u64,23u64);
                let mut data=xs.clone();
                let copy=shuffled::<Vec<u32>>(&p,&data);
                reorder(&p,&mut data);
                let mut block=make::<[u8;3]>(&p);
                refill(&p,&mut block);
                let mut word=make::<u64>(&p);
                refill(&p,&mut word);
                (bytes,a,b,draw,copy,data,block.len() as u32)
            }
        }"#;
    verify(source, "result.3==23", "result.3==22");
    assert!(
        rejected(&source.replace("result.1.len()==n", "result.1.len()==0")).contains("ensures")
    );
}

#[test]
fn generic_trait_obligations_reject_the_wrong_owner_and_associated_types_even_without_a_draw() {
    for (bound, ty, why) in [
        ("Gen", "u32", "does not implement Gen"),
        ("Gen", "Bytes", "does not implement Gen"),
        ("Gen", "[u32;3]", "does not implement Gen"),
        ("Fill", "[u16;3]", "does not implement Fill"),
        ("GenLen", "BytesN<4>", "does not implement GenLen"),
        ("GenRange", "u32", "does not implement GenRange"),
        ("Shuffle", "Bytes", "does not implement Shuffle"),
        ("ToShuffled", "u64", "does not implement ToShuffled"),
        ("GenLen<Len=u64>", "Bytes", "GenLen::Len"),
        ("GenRange<RangeBound=u32>", "u64", "GenRange::RangeBound"),
        (
            "ToShuffled<Shuffled=Vec<u64>>",
            "Vec<u32>",
            "ToShuffled::Shuffled",
        ),
    ] {
        let code = format!(
            r#"
            use soroban_sdk::prng::{{Gen,Fill,GenLen,GenRange,Shuffle,ToShuffled}};
            fn demand<T:{bound}>()->u32{{1}}
            #[contractimpl] impl Test {{
                pub fn bad()->u32{{demand::<{ty}>()}}
            }}"#
        );
        let failure = error(&code);
        assert!(failure.contains(why), "{ty}: {bound}: {failure}");
    }
    // A local declaration with the same spelling must not inherit the
    // SDK's blanket support for u64 through the generic obligation.
    let private = r#"
        trait Gen { fn gen(n:u32)->Self; }
        struct Local(u32);
        impl Gen for Local { fn gen(n:u32)->Self { Self(n) } }
        fn demand<T:Gen>()->u32 { 1 }
        #[contractimpl] impl Test {
            pub fn local()->u32 reads {} ensures {result==1} { demand::<Local>() }
        }"#;
    model(private);
    let failure = error(&private.replace("demand::<Local>()", "demand::<u64>()"));
    assert!(failure.contains("does not implement Gen"), "{failure}");
}

#[test]
fn a_wrapper_can_draw_builtin_or_user_values_but_cannot_widen_u32_to_u64() {
    let source = r#"
        use soroban_sdk::prng::{Gen,Prng};
        struct Wrapper<T>(T);
        impl<T:Gen> Gen for Wrapper<T> {
            fn gen(p:&Prng)->Self { Self(p.gen::<T>()) }
        }
        struct Face(u64);
        impl Gen for Face {
            fn gen(p:&Prng)->Self { Self(p.gen_range::<u64>(16..=16)) }
        }
        #[contractimpl] impl Test {
            pub fn samples(e:Env)->(BytesN<6>,u64)
                reads {}
                ensures {result.0.len()==6 && result.1==16}
            {
                let p=e.prng();
                let _=p.gen::<Wrapper<u64>>().0;
                let block=p.gen::<Wrapper<BytesN<6>>>();
                let face:Wrapper<Face>=p.gen();
                (block.0,face.0.0)
            }
        }"#;
    verify(source, "result.1==16", "result.1==15");
    let failure = error(&source.replace("Wrapper<u64>", "Wrapper<u32>"));
    assert!(failure.contains("does not implement Gen"), "{failure}");
}

const GENERIC: &str = r#"
    use core::ops::{Bound,RangeBounds};
    use soroban_sdk::prng::{Prng,Gen,GenRange,GenLen,Fill,Shuffle,ToShuffled};
    #[derive(Clone)] struct Packet<T>(T,u64);
    impl<T:Copy+Default> Gen for Packet<T> {
        fn gen(p:&Prng)->Self { Self(T::default(),p.gen_range::<u64>(2..=2)) }
    }
    impl<T:Copy> GenLen for Packet<T> {
        type Len=T;
        fn gen_len(p:&Prng,n:Self::Len)->Self { Self(n,p.gen_range::<u64>(3..=3)) }
    }
    impl<T:Copy+Default> GenRange for Packet<T> {
        type RangeBound=T;
        fn gen_range(p:&Prng,r:impl RangeBounds<Self::RangeBound>)->Self {
            let end=match r.end_bound() {
                Bound::Included(&n)|Bound::Excluded(&n)=>n,
                Bound::Unbounded=>T::default(),
            };
            Self(end,p.gen_range::<u64>(4..=4))
        }
    }
    impl<T:Copy> Fill for Packet<T> {
        fn fill(&mut self,p:&Prng) { self.1+=p.gen_range::<u64>(5..=5); }
    }
    impl<T:Copy> Shuffle for Packet<T> {
        fn shuffle(&mut self,p:&Prng) { self.1+=p.gen_range::<u64>(8..=8); }
    }
    struct Reduced<T>(T);
    impl<T:Copy> ToShuffled for Reduced<T> {
        type Shuffled=T;
        fn to_shuffled(&self,p:&Prng)->Self::Shuffled {
            let _=p.gen_range::<u64>(6..=6);
            self.0
        }
    }"#;

#[test]
fn one_generic_helper_resolves_distinct_builtin_blanket_and_explicit_associated_types() {
    let source = format!(
        "{GENERIC}{}",
        r#"
        fn length<T:GenLen<Len=u32>>(p:&Prng, n:u32)->T { p.gen_len::<T>(n) }
        fn pick<T:GenRange<RangeBound=u64>>(p:&Prng)->T { p.gen_range::<T>(24u64..=24u64) }
        fn reorder<T: ToShuffled>(p:&Prng,x:T)->T::Shuffled {
            ToShuffled::to_shuffled(&x,p)
        }
        #[contractimpl] impl Test {
            pub fn compare(e:Env)->(u32,u32,u64,u64,u64,u64,u64)
                reads {}
                ensures {result.0==4 && result.1==25}
                ensures {result.2==24 && result.3==24}
                ensures {result.4==3 && result.5==11 && result.6==40}
            {
                let p=e.prng();
                let bytes=length::<Bytes>(&p,4);
                let packet=length::<Packet<u32>>(&p,25);
                let a=pick::<u64>(&p);
                let b=pick::<Packet<u64>>(&p);
                let before=packet.1;
                let copy=reorder(&p,packet);
                let scalar=reorder(&p,Reduced(40u64));
                (bytes.len(),copy.0,a,b.0,before,copy.1,scalar)
            }
        }"#
    );
    verify(&source, "result.5==11", "result.5==3");
    for (before, after, reason) in [
        (
            "length::<Packet<u32>>",
            "length::<Packet<u64>>",
            "GenLen::Len",
        ),
        (
            "pick::<Packet<u64>>",
            "pick::<Packet<u32>>",
            "GenRange::RangeBound",
        ),
        (
            "reorder(&p,packet)",
            "reorder(&p,Packet(Bytes::new(&e),0u64))",
            "does not implement Copy",
        ),
    ] {
        let failure = error(&source.replace(before, after));
        assert!(failure.contains(reason), "{after}: {failure}");
    }
}

#[test]
fn generic_prng_owners_resolve_each_impl_before_capturing_the_range() {
    let source = format!(
        "{GENERIC}{}",
        r#"
        #[contractimpl] impl Test {
            pub fn generic(e:Env)->(u32,u64,u64,u64,u64,u32,i32,u64,u64)
                reads {}
                ensures {result.0==0 && result.1==2 && result.2==7 && result.3==15 && result.4==15}
                ensures {result.5==31 && result.6== -4 && result.7==4 && result.8==44}
            {
                let p=e.prng();
                let mut a:Packet<u32>=p.gen();
                let before=a.1;
                p.fill(&mut a);
                let copy:<Packet<u32> as ToShuffled>::Shuffled=a.to_shuffled(&p);
                let filled=a.1;
                <Packet<u32> as Shuffle>::shuffle(&mut a,&p);
                let len:<Packet<u32> as GenLen>::Len=31;
                let b=<Packet<u32> as GenLen>::gen_len(&p,len);
                let hi:<Packet<i32> as GenRange>::RangeBound= -4;
                let c=p.gen_range::<Packet<i32>>(-7i32..=hi);
                let reduced=Reduced(44u64);
                let d:<Reduced<u64> as ToShuffled>::Shuffled=ToShuffled::to_shuffled(&reduced,&p);
                (a.0,before,filled,copy.1,a.1,b.0,c.0,c.1,d)
            }
        }"#
    );
    verify(&source, "result.2==7", "result.2==15");
    assert!(rejected(&source.replace("result.6== -4", "result.6== -7")).contains("ensures"));
}

#[test]
fn generic_prng_projections_and_calls_do_not_bypass_the_owner_constraints() {
    for (statement, why) in [
        (
            "let _=p.gen_len::<Packet<Bytes>>(Bytes::new(&e));",
            "does not implement Copy",
        ),
        (
            "let _: <Packet<Bytes> as GenLen>::Len=Bytes::new(&e);",
            "does not implement Copy",
        ),
        (
            "let _: <Packet<Bytes> as ToShuffled>::Shuffled=Packet(Bytes::new(&e),0u64);",
            "does not implement Copy",
        ),
        (
            "let _=p.gen_range::<Packet<bool>>(true..false);",
            "primitive integer",
        ),
        (
            "let _=p.gen_range::<Packet<u64>>(1u32..4u32);",
            "U64 endpoints",
        ),
        (
            "let _=Packet::gen_range(&p,..);",
            "specify the GenRange owner",
        ),
        ("let _=p.gen_len::<Packet<u64>>(1u32);", "expected U64"),
        ("let _=p.gen::<Reduced<u64>>();", "SDK Gen implementation"),
    ] {
        let code=format!("{GENERIC} #[contractimpl] impl Test {{pub fn invalid(e:Env){{let p=e.prng();{statement}}}}}");
        let failure = error(&code);
        assert!(failure.contains(why), "{statement}: {failure}");
    }
}

#[test]
fn generators_use_their_concrete_len_and_share_the_builtin_namespace() {
    verify(
        r#"
        use soroban_sdk::prng::{Prng,Gen,GenLen,Fill};
        struct Number(u64);
        impl Gen for Number {
            fn gen(g:&Prng)->Self { Self(g.gen_range::<u64>(10..=10)) }
        }
        impl GenLen for Number {
            type Len=u64;
            fn gen_len(g:&Prng,n:Self::Len)->Self {
                Self(g.gen_range::<u64>(n..=n))
            }
        }
        impl Fill for Number {
            fn fill(&mut self,g:&Prng){ self.0+=g.gen_range::<u64>(1..=1); }
        }
        #[contractimpl] impl Test {
            pub fn generate(e:Env)->(u64,u64,u64,u64,u32)
                reads {}
                ensures {result.0==12 && result.1==10 && result.2==18 && result.3==20 && result.4==3}
            {
                let g=e.prng();
                let mut a:Number=Gen::gen(&g);
                let alias=&mut a;
                g.fill(alias);
                <Number as Fill>::fill(alias,&g);
                let b=<Number as Gen>::gen(&g);
                let _=<Number>::gen(&g);
                let n:<Number as GenLen>::Len=18;
                let c=Number::gen_len(&g,n);
                let d=<Number as GenLen>::gen_len(&g,20);
                let width:<Bytes as GenLen>::Len=3;
                let bytes:Bytes=GenLen::gen_len(&g,width);
                (a.0,b.0,c.0,d.0,bytes.len())
            }
        }"#,
        "result.0==12",
        "result.0==11",
    );
}

#[test]
fn shuffle_blanket_mutates_only_the_copy_and_custom_shuffled_can_change_type() {
    verify(
        r#"
        use soroban_sdk::prng::{Prng, Shuffle, ToShuffled};
        #[derive(Clone)] struct Card(u64);
        impl Shuffle for Card {
            fn shuffle(&mut self,g:&Prng){ self.0+=g.gen_range::<u64>(3..=3); }
        }
        struct Strip(u32);
        impl ToShuffled for Strip {
            type Shuffled=Bytes;
            fn to_shuffled(&self,p:&Prng)->Self::Shuffled{p.gen_len::<Bytes>(self.0)}
        }
        #[contractimpl] impl Test {
            pub fn mix(e:Env)->(u64,u64,u64,u64,u32,u32)
                reads {}
                ensures {result.0==2 && result.1==5 && result.2==5 && result.3==8 && result.4==4 && result.5==7}
            {
                let g=&e.prng();
                let mut card=Card(2);
                let a:<Card as ToShuffled>::Shuffled=card.to_shuffled(g);
                let b=Card::to_shuffled(&card,g);
                let old=card.0;
                Shuffle::shuffle(&mut card,g);
                <Card as Shuffle>::shuffle(&mut card,g);
                let s=Strip(4);
                let raw:<Strip as ToShuffled>::Shuffled=<Strip as ToShuffled>::to_shuffled(&s,g);
                let other=Strip(7);
                let tail=other.to_shuffled(g);
                (old,a.0,b.0,card.0,raw.len(),tail.len())
            }
        }"#,
        "result.0==2",
        "result.0==5",
    );
}

const RANGE: &str = r#"
    use core::ops::{Bound::{Included,Excluded,Unbounded},RangeBounds};
    use soroban_sdk::prng::{GenRange,Prng};
    struct Face(u64);
    impl GenRange for Face {
        type RangeBound=u64;
        fn gen_range(p:&Prng,r:impl RangeBounds<Self::RangeBound>)->Self{
            let bounds=r;
            Self(p.gen_range::<u64>(bounds))
        }
    }"#;

#[test]
fn delegated_draw_uses_owned_endpoints_once_and_respects_exhaustion() {
    let source = format!(
        "{RANGE}{}",
        r#"
        struct Forward(u64);
        impl GenRange for Forward {
            type RangeBound=u64;
            fn gen_range(p:&Prng,r:impl RangeBounds<u64>)->Self{
                let face=p.gen_range::<Face>(r);
                Self(face.0)
            }
        }
        #[contractimpl] impl Test {
            pub fn draw(e:Env, consume:bool)->(u64,u64,u64,u64,u32)
                reads {} requires { !consume } traps_if { consume }
                ensures {result.0==7 && result.1==13 && result.2==9 && result.3==0 && result.4==2}
            {
                let p=e.prng();
                let mut visits=0u32;
                let a=p.gen_range::<Forward>((
                    Excluded({visits+=1; 6u64}),
                    Excluded({assert!(visits==1); visits+=1; 8u64})
                ));
                let threshold:<Face as GenRange>::RangeBound=13;
                let r=threshold..=threshold;
                let b:Face=GenRange::gen_range(&p,r);
                let mut live=9u64..=9u64;
                if consume {let _=live.next();}
                let c=<Face as GenRange>::gen_range(&p,live);
                let d=Face::gen_range(&p,(Unbounded,Included(0u64)));
                (a.0,b.0,c.0,d.0,visits)
            }
        }"#
    );
    verify(&source, "result.3==0", "result.3==1");
    let no_trap = rejected(&source.replace("if consume", "if false"));
    assert!(no_trap.contains("traps_if"), "{no_trap}");
}

#[test]
fn a_range_implementation_can_inspect_or_ignore_the_range_before_any_adjustment() {
    let source = format!(
        "{RANGE}{}",
        r#"
        struct Probe(bool);
        impl GenRange for Probe {
            type RangeBound=i32;
            fn gen_range(_g:&Prng,r:impl RangeBounds<i32>)->Self{ Self(r.contains(&-2)) }
        }
        struct Choose(u64);
        impl GenRange for Choose {
            type RangeBound=u64;
            fn gen_range(p:&Prng,r:impl RangeBounds<u64>)->Self{
                if r.contains(&4u64){Self(p.gen_range::<u64>(r))}
                else {Self(33)}
            }
        }
        #[contractimpl] impl Test {
            pub fn test(e:Env)->(bool,bool,bool,u64,u64,u64,u64,u64)
                reads {}
                ensures {result.0 && !result.1 && !result.2}
                ensures {result.3==33 && result.4==33 && result.5==4 && result.6==0 && result.7==u64::MAX}
            {
                let p=e.prng();
                let a:Probe=p.gen_range(-3i32..=-2i32);
                let b=p.gen_range::<Probe>((Excluded(-2i32),Unbounded));
                let mut range=-2i32..=-2i32;
                let _=range.next();
                let c=p.gen_range::<Probe>(range);
                let d=p.gen_range::<Choose>((Excluded(u64::MAX),Unbounded));
                let e1=p.gen_range::<Choose>(..0u64);
                let f=p.gen_range::<Choose>(4u64..=4);
                let lo=p.gen_range::<Face>(..1u64);
                let hi=p.gen_range::<Face>(u64::MAX..);
                (a.0,b.0,c.0,d.0,e1.0,f.0,lo.0,hi.0)
            }
        }"#
    );
    verify(&source, "result.0 &&", "!result.0 &&");
}

#[test]
fn endpoints_are_borrowed_and_rebuilding_a_pair_does_not_consume_the_range() {
    let source = format!(
        "{RANGE}{}",
        r#"
        use core::ops::Bound;
        struct Endpoints(u64,u64,u64,u64,u64);
        impl GenRange for Endpoints {
            type RangeBound=u64;
            fn gen_range(p:&Prng,r:impl RangeBounds<u64>)->Self {
                let first=RangeBounds::start_bound(&r);
                let lo=match first {
                    Bound::Included(x)=>*x,
                    Bound::Excluded(&x)=>x+1,
                    Bound::Unbounded=>0,
                };
                let last=r.end_bound().cloned();
                let a=p.gen_range::<u64>((first,r.end_bound()));
                let b=p.gen_range::<Face>((r.start_bound().cloned(),last));
                let c=p.gen_range::<u64>(r);
                // The primitive in last is owned and survives moving r.
                let hi=match last {
                    Included(x)=>x,
                    Excluded(x)=>x-1,
                    Unbounded=>u64::MAX,
                };
                Self(lo,hi,a,b.0,c)
            }
        }
        #[contractimpl] impl Test {
            pub fn samples(e:Env)->(u64,u64,u64,u64,u64,u64,u64)
                reads {}
                ensures {result.0==5 && result.1==5 && result.2==5 && result.3==5 && result.4==5}
                ensures {result.5==0 && result.6==u64::MAX}
            {
                let g=e.prng();
                let a=g.gen_range::<Endpoints>((Excluded(4u64),Excluded(6u64)));
                let b=g.gen_range::<Endpoints>(..=0u64);
                let c=g.gen_range::<Endpoints>(u64::MAX..);
                (a.0,a.1,a.2,a.3,a.4,b.0,c.1)
            }
        }"#
    );
    verify(&source, "result.3==5", "result.3==4");
}

#[test]
fn saved_inclusive_end_changes_to_excluded_when_exhausted_even_in_lower_position() {
    let source = format!(
        "{RANGE}{}",
        r#"
        struct Inspect(u64,u64,bool);
        impl GenRange for Inspect {
            type RangeBound=u64;
            fn gen_range(p:&Prng,r:impl RangeBounds<u64>)->Self {
                let tip=RangeBounds::end_bound(&r);
                let n=match tip { Included(x)|Excluded(x)=>*x,_=>0u64 };
                let complete=if let (Excluded(&5))=tip { true } else { false };
                let upper=if complete {6u64} else {5u64};
                let rerouted=p.gen_range::<Face>((tip,Included(&upper)));
                Self(n,rerouted.0,complete)
            }
        }
        struct Probe(bool);
        impl GenRange for Probe {
            type RangeBound=i32;
            fn gen_range(_p:&Prng,r:impl RangeBounds<i32>)->Self {
                let tip=r.end_bound();
                let z=matches!(r.start_bound().cloned(),Included(-8));
                Self(z && matches!(tip,Excluded(x) if *x==-2))
            }
        }
        struct DropLower(u64);
        impl GenRange for DropLower {
            type RangeBound=u64;
            fn gen_range(p:&Prng,r:impl RangeBounds<u64>)->Self {
                Self(p.gen_range::<u64>((Unbounded,r.end_bound())))
            }
        }
        #[contractimpl] impl Test {
            pub fn inspect(e:Env,consume:bool)->(u64,u64,bool,bool,u64)
                reads {}
                ensures {result.0==5 && result.2==consume && result.3 && result.4==0}
                ensures {(!consume && result.1==5) || (consume && result.1==6)}
            {
                let g=e.prng();
                let mut r=5u64..=5u64;
                if consume {let _=r.next();}
                let a=g.gen_range::<Inspect>(r);
                let b=g.gen_range::<Probe>(-8i32..-2i32);
                // The original range is empty. Only the reconstructed
                // range, after ignoring the lower endpoint, is sampled.
                let c=g.gen_range::<DropLower>(12u64..=0u64);
                (a.0,a.1,a.2,b.0,c.0)
            }
        }"#
    );
    verify(&source, "result.2==consume", "result.2!=consume");
}

#[test]
fn invalid_bound_uses_cannot_move_a_range_twice_or_change_a_borrowed_payload() {
    for (body,reason) in [
        ("let _=p.gen_range::<u64>(r); let end=r.end_bound(); Self(0)", "already been moved"),
        ("let end=r.end_bound(); let _=p.gen_range::<u64>(r); Self(match end {Included(&n)=>n,_=>0})", "already been moved"),
        ("let edge=r.start_bound(); let _=p.gen_range::<u64>(r); Self(p.gen_range::<u64>(r))", "already been moved"),
        ("let end=r.end_bound(1); Self(0)", "accessors take no arguments"),
        ("let lo=RangeBounds::start_bound(r); Self(0)", "by shared reference"),
        ("let end=r.end_bound().copied(); Self(0)", ".cloned()"),
        ("let end=r.end_bound().cloned().cloned(); Self(0)", ".cloned()"),
        ("Self(p.gen_range::<u64>((r.start_bound(),r.end_bound().cloned())))", "matching endpoint"),
        ("Self(match r.start_bound(){Some(x)=>x,_=>0})", "match the GenRange bound"),
        ("Self(match r.end_bound().cloned(){Included(&x)=>x,_=>0})", "shared Bound payload"),
        ("Self(match r.start_bound(){Included(&x)|Excluded(x)=>x,_=>0})", "different binding types"),
        ("Self(match r.start_bound(){ Included(&x)=>x,Unbounded=>0 })", "non-exhaustive"),
    ] {
        let src=RANGE.replace("let bounds=r;", "").replace("Self(p.gen_range::<u64>(bounds))", body);
        let failure=error(&format!("{src} #[contractimpl] impl Test {{pub fn bad(e:Env){{let _=e.prng().gen_range::<Face>(1u64..=5);}}}}"));
        assert!(failure.contains(reason),"{body}: {failure}");
    }
}

#[test]
fn trait_names_do_not_grant_prng_implementation_status() {
    let code = r#"
        use soroban_sdk::prng::{Gen, Prng};
        struct Number(u64);
        impl Number { fn gen(p:&Prng)->Self { Self(p.gen_range(12u64..=12)) } }
        #[contractimpl] impl Test {
            pub fn from_method(e:Env)->u64 reads {} ensures {result==12} {
                let n=Number::gen(&e.prng());
                n.0
            }
        }"#;
    model(code);
    for call in [
        "e.prng().gen::<Number>()",
        "<Number as Gen>::gen(&e.prng())",
    ] {
        let failure = error(&code.replace("Number::gen(&e.prng())", call));
        assert!(failure.contains("SDK Gen implementation"), "{failure}");
    }
    model(
        r#"
        trait Gen {fn gen(n:u32)->Self;}
        struct Local(u32);
        impl Gen for Local { fn gen(n:u32)->Self {Self(n)} }
        #[contractimpl] impl Test {
            pub fn local(n:u32)->u32 reads {} ensures { result==n } {
                let row=<Local as Gen>::gen(n);
                row.0
            }
        }"#,
    );
}

#[test]
fn custom_method_calls_check_associated_types_receivers_and_handles() {
    for (statement, why) in [
        ("let _=g.gen_len::<Size>(9u32);", "expected U64"),
        ("let _:Other=g.gen::<Size>();", "SDK Gen implementation"),
        ("let _:Size=GenLen::gen_len(g,4u64);", "PRNG"),
        ("let _:Size=GenLen::gen_len(&e.ledger(),4u64);", "PRNG"),
        ("let _:Size=GenLen::gen_len(&g);", "expects 2"),
        (
            "let _=<Size as GenLen>::gen_len::<u32>(&g,3u64);",
            "type arguments",
        ),
        ("let _=GenLen::<Size>::gen_len(&g,3u64);", "type arguments"),
        (
            "let _=g.gen_len::<Other>(4u64);",
            "SDK GenLen implementation",
        ),
        ("g.fill::<Other>(&mut size);", "does not match"),
        ("g.fill(&mut size);", "SDK Fill implementation"),
        ("g.shuffle(&mut size);", "SDK Shuffle implementation"),
        (
            "let mut n=0u32; g.shuffle(&mut n);",
            "shuffle expects a Vec",
        ),
        ("let _=ToShuffled::to_shuffled(size,&g);", "shared receiver"),
        (
            "let _=ToShuffled::to_shuffled(&size,&g);",
            "SDK ToShuffled implementation",
        ),
    ] {
        let failure = error(&format!(
            r#"
            use soroban_sdk::prng::{{GenLen,ToShuffled,Prng}};
            struct Size(u64);
            struct Other(u64);
            impl GenLen for Size {{
                type Len=u64;
                fn gen_len(p:&Prng,len:u64)->Self{{Self(p.gen_range(0..=len))}}
            }}
            #[contractimpl] impl Test {{
                pub fn bad(e:Env){{let g=e.prng();let mut size=Size(2);{statement}}}
            }}"#
        ));
        assert!(failure.contains(why), "{statement}: {failure}");
    }
    let why = error(
        r#"
        use soroban_sdk::prng::{Prng,Shuffle,ToShuffled};
        #[derive(Clone)] struct Overlap(u64);
        impl Shuffle for Overlap { fn shuffle(&mut self,p:&Prng) { self.0=p.gen(); } }
        impl ToShuffled for Overlap {
            type Shuffled=u64;
            fn to_shuffled(&self,p:&Prng)->u64 { p.gen() }
        }
        #[contractimpl] impl Test {pub fn bad(){}}
    "#,
    );
    assert!(why.contains("conflicting SDK ToShuffled"), "{why}");
}

#[test]
fn delegated_ranges_cannot_change_type_borrow_twice_or_reuse_a_moved_argument() {
    for (parameter, why) in [
        ("_", "give the GenRange argument a name"),
        ("mut r", "named GenRange argument"),
    ] {
        let implementation = RANGE
            .replace(",r:impl", &format!(",{parameter}:impl"))
            .replace("let bounds=r;", "let bounds=0u64..=1;");
        let failure = error(&format!(
            "{implementation} #[contractimpl] impl Test {{ pub fn empty() {{}} }}"
        ));
        assert!(failure.contains(why), "{failure}");
    }
    for (item, body, arg, why) in [
        ("u64", "Self(p.gen_range(r))", "&live", "by value"),
        ("u64", "Self(p.gen_range(&r))", "live", "by value"),
        ("u32", "Self(0)", "1u8..7u8", "U32 endpoints"),
        ("u32", "Self(0)", "1usize..7usize", "U32 endpoints"),
        (
            "u32",
            "Self(r.contains(&5u8) as u64)",
            "small",
            "U32 endpoints",
        ),
        ("u64", "Self(p.gen_range(r))", "true", "range or two bounds"),
        ("u64", "Self(p.gen_range(r))", "small", "U64 endpoints"),
        (
            "u32",
            "Self(p.gen_range::<u64>(r))",
            "small",
            "u64 endpoints",
        ),
        (
            "u64",
            "let _=p.gen_range::<u64>(r); Self(p.gen_range::<u64>(r))",
            "live",
            "already been moved",
        ),
        (
            "u64",
            "let _=p.gen_range::<u64>(r); Self(r.contains(&5u64) as u64)",
            "live",
            "already been moved",
        ),
        (
            "u64",
            "let alias=&r; Self(p.gen_range::<u64>(alias))",
            "live",
            "by value",
        ),
        (
            "u64",
            "Self(r.contains(5u64) as u64)",
            "live",
            "shared endpoint",
        ),
        (
            "u64",
            "let other=p.gen_range::<Small>(r); Self(other.0)",
            "live",
            "wrong GenRange",
        ),
        ("bool", "Self(1)", "true..false", "primitive integer"),
    ] {
        let source = format!(
            r#"
            use core::ops::RangeBounds;
            use soroban_sdk::prng::{{GenRange,Prng}};
            struct Small(u64);
            impl GenRange for Small {{
                type RangeBound=u32;
                fn gen_range(_p:&Prng,x:impl RangeBounds<u32>)->Self{{Self(1)}}
            }}
            struct Example(u64);
            impl GenRange for Example {{
                type RangeBound={item};
                fn gen_range(p:&Prng,r:impl RangeBounds<Self::RangeBound>)->Self{{{body}}}
            }}
            #[contractimpl] impl Test {{
                pub fn bad(e:Env){{ let live=1u64..=9; let small=1u32..=9;
                    let _=e.prng().gen_range::<Example>({arg});
                }}
            }}"#
        );
        let failure = error(&source);
        assert!(failure.contains(why), "{body} {arg}: {failure}");
    }
}
