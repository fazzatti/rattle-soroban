//! Type arguments are local to the implementing block and the selected
//! method. No generic product or helper may leak into the SDK interface.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

#[test]
fn the_revision_guest_exports_only_two_concrete_functions() {
    let source = include_str!("../../parity/revisions/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/revisions/contract.rt"));
    model(
        source
            .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
            .unwrap(),
    );
    let module = compile_unverified(source).unwrap();
    assert_eq!(module.wasm, compile_unverified(reference).unwrap().wasm);
    let artifact = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(artifact.functions.len(), 2);
    assert_eq!(artifact.specification.len(), 2);
}

#[test]
fn receiver_inference_and_method_arguments_bind_independent_types() {
    let src = r#"
        #[derive(Copy,Clone)]struct Entry<T>{item:T}
        impl<A:Copy> Entry<A> {
            fn new(item:A)->Self { Self{item} }
            fn value(&self)->A {self.item}
            fn annotate<U>(&self,label:U)->(A,U) where U:Copy {(self.item,label)}
            fn change(&mut self,item:A)->A {
                let old=self.item;
                *self=Self::new(item);
                old
            }
        }
        type Amount=Entry<u64>;
        fn keep<T:Copy>(v:T)->T{v}
        #[contract]pub fn run()->bool ensures{result}{
            let mut debit:Entry<u64>=Entry::new(4);
            let old=debit.change(9);
            let a=debit.annotate::<bool>(true);
            let b=Entry::<u64>::annotate::<u32>(&debit,1);
            let f=Some(Amount::new(6)).as_ref().map(Entry::value).unwrap();
            let copy=keep(debit);
            f==6 && old==4 && a.0==9 && a.1 && b.0==9 && b.1==1 && copy.item==9
        }
    "#;
    model(src);
    let error = proof_error(&src.replace("old==4", "old==9"));
    assert!(error.contains("ensures"), "{error}");
}

#[test]
fn named_construction_updates_and_nested_destructuring_preserve_source_order() {
    model(
        r#"
        #[derive(Copy,Clone)]struct Pair<T>{left:T,right:T}
        struct Wrapped<T>(T);
        impl<T> Wrapped<T> {
            fn new(v:T)->Self {Self(v)}
            fn unwrap(self)->T {let Self(v)=self;v}
        }
        type Prices=Pair<u32>;
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let p=Pair{right:{n+=1;n},left:{n+=1;n}};
            let q=Pair{left:5,..p};
            let Prices{left,right}=Prices{..q};
            let deferred=Pair{left:9,right:12u64};
            let f=Wrapped::new(Wrapped(7u32)).unwrap();
            let value=match f {Wrapped::<u32>(v)=>v};
            n==2 && p.right==1 && p.left==2 && left==5 && right==1 &&
            value==7 && deferred.left==9u64
        }
    "#,
    );
}

#[test]
fn const_arguments_work_in_bounds_aliases_and_array_shapes() {
    model(
        r#"
        #[derive(Copy,Clone)]struct Window<T,const N:usize>([T;N]);
        impl<T,const N:usize> Window<T,N> where T:Copy {
            fn width(&self)->u32 {N as u32}
            fn item(&self,i:u32)->T{self.0[i as usize]}
        }
        fn first<T:Copy,const N:usize>(w:Window<T,N>)->T{w.item(0)}
        fn copy<T:Copy>(x:T)->T{x}
        type Three=Window<u32,3>;
        #[contract]pub fn run()->bool ensures{result}{
            let w=Window([4u32,7,9]);
            let small=Window::<bool,2>([true,false]);
            let v=copy(w);
            first(v)==4 && v.width()==3 && Three::item(&v,1)==7 &&
                first(small) && small.width()==2
        }
    "#,
    );
}

#[test]
fn generic_defaults_and_aliases_do_not_discard_type_information() {
    model(
        r#"
        #[derive(Default,Copy,Clone)]struct Value<T>{inner:T}
        impl<T:Default> Value<T> {
            fn blank()->Self{Self::default()}
        }
        struct State<T>(T);
        impl<T:Default> State<T>{fn default()->Self{Self(T::default())}}
        #[contract]pub fn run()->bool ensures{result}{
            let manual=State::<u32>::default();
            let x=Value::<bool>::default();
            let y:Value<u64>=Default::default();
            let z=Value::<u32>::blank();
            manual.0==0 && !x.inner && y.inner==0 && z.inner==0
        }
    "#,
    );
}

#[test]
fn ill_formed_implementations_and_unsupported_bounds_fail_at_the_source() {
    for (body, why) in [
        ("impl Boxed<u32>{}", "impl<T> Record<T>"),
        ("impl<T> Boxed<T,T>{}", "impl<T> Record<T>"),
        ("impl<T> Boxed<u32>{}", "impl<T> Record<T>"),
        ("impl<T> Boxed<T> for Other{}", "impl<T> Record<T>"),
        ("impl<'a> Boxed<'a>{}", "impl<T> Record<T>"),
        ("impl<T:Unbounded> Boxed<T>{}", "unsupported generic bound"),
        ("impl Boxed{}", "declared type and const parameters"),
        (
            "impl<const N:usize> Boxed<N>{}",
            "declared type and const parameters",
        ),
        (
            "#[contracttype]struct Wire<T>(T);",
            "generic records must be local",
        ),
        ("struct Borrow<T>(&T);", "owned value"),
        ("struct Invalid<T:Other>{v:T}", "unsupported generic bound"),
    ] {
        let error = diagnostic(&format!(
            "struct Boxed<T>(T); {body} #[contract]pub fn run(){{}}"
        ));
        assert!(error.contains(why), "{body} => {error}");
    }
}

#[test]
fn concrete_instantiations_are_checked_before_codegen() {
    let prelude = r#"
        struct Boxed<T:Copy>(T);
        impl<T:Copy> Boxed<T>{fn new(x:T)->Self{Self(x)}}
        struct Record<T>{a:T,b:T}
        type Count=Boxed<u32>;
    "#;
    for (statement, why) in [
        ("let _=Boxed::<u64>::new(1u32);", "expected U64"),
        ("let v:Boxed=Boxed(1u32);", "concrete type arguments"),
        (
            "let _=Boxed::new::<u64>(0);",
            "expected 0 generic arguments",
        ),
        ("let _=Boxed::<u32,u32>(1);", "expected 1 generic arguments"),
        ("let _=Boxed::<3>(1);", "wrong kind"),
        ("let _=Boxed::<_>::default();", "cannot infer"),
        ("let _=Boxed::<u32>::default();", "no derived default"),
        ("let _=Boxed{0:1};", "tuple constructor"),
        ("let _=Record(1,2);", "use named fields"),
        ("let _=Count(1u32);", "original tuple constructor"),
        ("let _=Record{a:1,a:2};", "duplicate field"),
        (
            "let _=Record{a:1,..Record{a:2,b:3}};",
            "bind the struct update base",
        ),
        (
            "let b=Boxed(1);let Boxed::<bool>(x)=b;",
            "matching product pattern",
        ),
        (
            "let _=Boxed::new(Record{a:1,b:2});",
            "does not implement Copy",
        ),
    ] {
        let error = diagnostic(&format!("{prelude} #[contract]pub fn run(){{{statement}}}"));
        assert!(error.contains(why), "{statement} => {error}");
    }
}

#[test]
fn generic_records_are_rejected_at_every_public_boundary() {
    for tail in [
        "#[contract]pub fn bad(v:Local<u32>){}",
        "#[contract]pub fn bad()->Option<Local<u32>>{None}",
        "#[contracttype]struct Public{item:Local<u32>} #[contract]pub fn ok(){}",
        "#[instance]static SLOT:Local<u32>; #[contract]pub fn ok(){}",
        "#[contract]pub fn bad(env:Env)->Val{Local(4u32).into_val(&env)}",
    ] {
        let error = diagnostic(&format!("struct Local<T>(T);{tail}"));
        assert!(
            error.contains("generic record Local is local"),
            "{tail} => {error}"
        );
    }
    let error =
        diagnostic("struct Node<T>{next:Option<Node<T>>,x:T} #[contract]pub fn run(v:Node<u32>){}");
    assert!(error.contains("recursive or excessively large"), "{error}");
    let _ = compile_unverified(&contract("struct Name<T>(T);#[contract]pub fn ok(){}")).unwrap();
}

#[test]
fn foreign_patterns_and_update_bases_cannot_change_a_generic_records_owner() {
    let prefix =
        "struct A<T>{v:T} struct B<T>{v:T} struct Plain{v:u32} enum X<T>{One(T)} enum Y<T>{One(T)}";
    for (bad, expected) in [
        ("let a=A{v:1u32};let B{v}=a;", "pattern"),
        ("let a:A<u32>=B{v:1u32};", "expected"),
        ("let a=A{v:1u32};let b=B::<u32>{..a};", "expected"),
        ("let a=Plain{v:1u32};let b=B::<u32>{..a};", "expected"),
        ("let b=B::<u32>{};", "expects"),
        ("let x:X<u32>=Y::One(1u32);", "expected"),
    ] {
        let message = diagnostic(&format!("{prefix} #[contract]pub fn run(){{{bad}}}"));
        assert!(message.contains(expected), "{bad}: {message}");
    }
}

#[test]
fn const_specialization_preserves_aliased_record_and_enum_shapes() {
    model(
        r#"
        extern crate alloc;
        use alloc::collections::{BTreeMap,BTreeSet};
        struct Block<T,const N:usize>([T;N]);
        enum Packet<T,const N:usize>{Empty,Data(Block<T,N>)}
        enum Envelope{Received(Packet<u32,2>)}
        type Fixed=Block<u32,2>;
        type Count=u32;
        fn id<T>(x:T)->T{x}
        fn first<T:Copy>(v:Block<T,2>)->T {v.0[0]}
        fn initial<T:Copy,const N:usize>(v:Packet<T,N>,n:T)->T{
            match v{Packet::Data(b)=>b.0[0],Packet::Empty=>n}
        }
        #[contract]pub fn run(n:u32)->bool ensures{result}{
            let a:Fixed=Block([n,3]);
            let b=Packet::Data(Block([n,4u32]));
            let wrapped=Envelope::Received(id(b));
            let got=match wrapped{Envelope::Received(p)=>initial(p,0)};
            let map=id(BTreeMap::<u32,u32>::new());
            let set=id(BTreeSet::<u32>::new());
            let v=id(alloc::vec![n,3]);
            first(a)==n && got==n && map.is_empty() && set.is_empty() && v[0]==n
        }
    "#,
    );
}

#[test]
fn borrowing_subobjects_keeps_origins_and_slice_bounds_distinct() {
    model(
        r#"
        struct Data{field:u32, words:[u32;2]}
        #[contract]pub fn run()->bool ensures{result}{
            let other=[4u32,5];
            let mut row=[1u32,2];
            let mut holder=Data{field:2,words:[3,4]};
            let cell=&mut row[1];
            let separate=other.element_offset(cell).is_none();
            let mut view:&mut [u32]=&mut holder.words;
            view[1]=7;
            let mut rest:&mut [u32]=&mut row;
            let first=rest.split_off_first_mut().unwrap();
            *first=6;
            let tail=rest[0];
            separate && holder.words[1]==7 && tail==2 && row[0]==6
        }
    "#,
    );
    let error = diagnostic(
        r#"
        struct Data{field:u32}
        #[contract]pub fn run()->bool{
            let other=[4u32,5];
            let mut holder=Data{field:2};
            let field=&mut holder.field;
            other.element_offset(field).is_none()
        }
    "#,
    );
    assert!(error.contains("share an allocation"), "{error}");
}

#[test]
fn typed_alias_patterns_and_manual_enum_defaults_respect_each_owner() {
    model(
        r#"
        struct Pair{a:u32,b:u32}
        type Named=Pair;
        struct Tagged<T>{value:T}
        type Selected<T>=Tagged<T>;
        type Count=Tagged<u32>;
        enum Choice{Empty,Value(u32)}
        impl Choice { fn default()->Self{Self::Value(7)} }
        #[derive(Default)]enum Mode{#[default]Ready,Paused}
        #[contract]pub fn run()->bool ensures{result}{
            let Named{a,b}=Named{a:1,b:2};
            let Selected{value}=Selected{value:a+b};
            let Count{value:second}=Count{value};
            let found=match Choice::default(){Choice::Empty=>0,Choice::Value(n)=>n};
            let ready=match Mode::default(){Mode::Ready=>true,Mode::Paused=>false};
            value==3 && second==3 && found==7 && ready
        }
    "#,
    );
    let bad = diagnostic("enum State {A(#[other]u32)} #[contract]pub fn run(){}");
    assert!(bad.contains("attributed field"), "{bad}");
    model("enum State {A(#[doc=\"amount\"]u32)} #[contract]pub fn run()->u32 ensures{result==2}{match State::A(2){State::A(n)=>n}}");
}

#[test]
fn a_valid_generic_layout_does_not_hide_a_bad_constructor_argument() {
    let decl = "struct Pair<T>(T,T);";
    for (call, reason) in [
        ("Pair::<u32>(true,1)", "expected U32"),
        ("Pair(unknown,true)", "unknown value"),
    ] {
        let err = diagnostic(&format!(
            "{decl} #[contract]pub fn run(){{let pair={call};}}"
        ));
        assert!(err.contains(reason), "{call}: {err}");
    }
    let missing = diagnostic(
        r#"
        struct Buffer<T,const N:usize>([T;N]);
        fn first<T:Copy>(data:Buffer<T,_>)->T{data.0[0]}
        #[contract]pub fn run()->u32{ first(Buffer([3u32])) }
    "#,
    );
    assert!(missing.contains("cannot infer"), "{missing}");
}
