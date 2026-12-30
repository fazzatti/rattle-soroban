//! Private trait implementations are monomorphized at the local type.
//! Only the annotated impl contributes SDK function signatures.
use crate::{diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

#[test]
fn the_same_generic_helper_uses_each_traits_concrete_policy() {
    let source = include_str!("../../parity/dispatch/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/dispatch/contract.rt"));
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
fn inherited_methods_constructors_and_callbacks_are_specialized_once_per_owner() {
    let source = r#"
        trait Units {
            fn open(amount:u32)->Self;
            fn read(&self)->u32;
            fn withdraw(&mut self, amount:u32)->Option<u32>;
            fn close(self)->u32;
            fn double(&self)->u32 { self.read().saturating_mul(2) }
        }
        struct Meter(u32);
        impl Units for Meter {
            fn open(amount:u32)->Meter {Self(amount)}
            fn read(&self)->u32 {self.0}
            fn withdraw(&mut self, amount:u32)->Option<u32>{
                self.0+=1;
                self.0=self.0.checked_sub(amount)?;
                Some(self.0)
            }
            fn close(mut self)->u32 {self.0+=1;self.0}
        }
        fn open<T:Units>(amount:u32)->T {T::open(amount)}
        fn settle<T>(account:&mut T)->u32 where T:Units {
            let _=<T as Units>::withdraw(account,12);
            account.double()
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut cap:Meter=open(4);
            let after=settle(&mut cap);
            let v=Units::read(&Meter(8));
            let a=Some(Meter(1)).map(Units::close).unwrap();
            let b=Some(Meter(2)).as_ref().map(<Meter as Units>::read).unwrap();
            let c=Units::close(open::<Meter>(6));
            after==10 && cap.0==5 && v==8 && a==2 && b==2 && c==7
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("after==10", "after==12"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn generic_implementations_preserve_owner_arguments_and_where_bounds() {
    model(
        r#"
        trait Stamp {
            fn next(self)->Self;
            fn count(&self)->u32;
            fn width()->u32;
            fn total(&self)->u32 {self.count()+Self::width()}
        }
        struct Tagged<T,const N:usize>{flags:[T;N], count:u32}
        impl<A:Copy,const M:usize> Stamp for Tagged<A,M>{
            fn next(mut self)->Tagged<A,M>{self.count+=1;self}
            fn count(&self)->u32 {self.count}
            fn width()->u32 {M as u32}
        }
        fn sum<T>(v:T)->u32 where T:Stamp { <T as Stamp>::total(&v) }
        type Small=Tagged<bool,2>;
        #[contract]pub fn run()->bool ensures{result}{
            let a=Tagged{flags:[true,false],count:5};
            let b=Tagged{flags:[7u32],count:10};
            let v=Stamp::next(a);
            let c=Stamp::count(&v);
            c==6 && sum(v)==8 && sum(b)==11 &&
              <Small as Stamp>::width()==2 && <Tagged<u32,1> as Stamp>::width()==1
        }
    "#,
    );
}

#[test]
fn independently_named_traits_work_on_the_same_wire_record() {
    model(
        r#"
        #[contracttype]struct Ledger{balance:u32}
        trait AddFunds{fn add(&mut self,n:u32);}
        trait Balance{fn get(&self)->u32;}
        impl AddFunds for Ledger{fn add(&mut self,n:u32){self.balance+=n}}
        impl Balance for Ledger{fn get(&self)->u32{self.balance}}
        fn deposit<T:AddFunds+Balance>(v:&mut T,n:u32)->u32{
            AddFunds::add(v,n);
            Balance::get(v)
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=Ledger{balance:3};
            let n=deposit(&mut v,4);
            n==7 && Balance::get(&Ledger{balance:4})==4 && v.balance==7
        }
    "#,
    );
}

#[test]
fn a_bound_checks_the_impl_header_even_when_no_method_is_called() {
    let reference = r#"
        struct Boxed<T>(T);
        trait Marker {}
        impl<A:Copy> Marker for Boxed<A>{}
        fn allowed<T:Marker>(_v:T)->bool {true}
        #[contract]pub fn run()->bool ensures{result}{allowed(Boxed(1u32))}
    "#;
    model(reference);
    for (replacement, reason) in [
        ("1u32", "does not implement Marker"),
        ("Boxed(Bytes::new(&env))", "does not implement Copy"),
    ] {
        let source = reference
            .replace("Boxed(1u32)", replacement)
            .replace("run()", "run(env:Env)");
        let err = diagnostic(&source);
        assert!(err.contains(reason), "{source}: {err}");
    }
}

#[test]
fn ownership_signatures_and_unambiguous_implementations_are_required() {
    for (case, reason) in [
        (
            "trait A{} impl A for Cell{} impl A for Cell{}",
            "overlapping impl A",
        ),
        (
            "trait Cell{} impl Cell for Cell{}",
            "duplicate trait and data type",
        ),
        (
            "trait A{fn f(&self);} impl A for Cell{fn f(self){}}",
            "does not match A::f",
        ),
        (
            "trait A{fn f(&mut self);} impl A for Cell{fn f(&self){}}",
            "does not match A::f",
        ),
        (
            "trait A{fn f(self);} impl A for Cell{fn f(v:Cell){}}",
            "does not match A::f",
        ),
        (
            "trait A{fn f(self)->Self;} impl A for Cell{fn f(self)->u32{self.0}}",
            "does not match A::f",
        ),
        (
            "trait A{fn f(self:Box<Self>);} impl A for Cell{fn f(self:Box<Self>){}}",
            "use self",
        ),
        (
            "trait A{fn f(self);} impl A for Cell{}",
            "missing required method",
        ),
        (
            "trait A{fn f(&self){}} trait B{fn f(&self){}} impl A for Cell{} impl B for Cell{}",
            "duplicate method Cell::f",
        ),
        (
            "trait A{fn f(&self){}} impl A for Cell{} impl Cell{fn f(&self){}}",
            "duplicate method Cell::f",
        ),
        ("#[contracttrait]trait A{fn f(&self);}", "unique concrete"),
        (
            "#[contracttrait]trait A{fn f();} impl A for Cell{fn f(){}}",
            "one local declaration",
        ),
    ] {
        let source = format!("struct Cell(u32); {case} #[contract]pub fn run(){{}}");
        let err = diagnostic(&source);
        assert!(err.contains(reason), "{case}: {err}");
    }
}

#[test]
fn only_trait_members_of_the_requested_type_can_be_called() {
    let source = r#"
        struct One(u32);
        struct Two(u32);
        struct Three(u32);
        trait Policy {
            fn get(&self)->u32{1}
            fn cap()->u32{5}
        }
        impl Policy for One{}
        impl Policy for Two{}
        impl Three {fn get(&self)->u32{self.0}}
        impl One {fn other(&self)->u32{self.0}}
        fn create()->One{One(1)}
        #[contract]pub fn run()->u32 { CALL }
    "#;
    for expression in [
        "Policy::cap()",
        "Policy::missing()",
        "Policy::other(&One(2))",
        "Policy::get(&Three(2))",
        "Policy::get(&(|| create())())",
        "<One>::Policy::get(&One(1))",
        "Policy::get(5u32)",
        "Policy::get::<u32>(&One(2))",
        "<One as Policy>::other(&One(2))",
        "<Three as Policy>::get(&Three(2))",
        "<u32 as Policy>::get(&5)",
    ] {
        let err = diagnostic(&source.replace("CALL", expression));
        assert!(err.contains("as Policy"), "{expression}: {err}");
    }
}

#[test]
fn nested_local_bounds_resolve_forward_references_across_modules() {
    let body = r#"
        use crate::api::Value as Quote;
        struct Wrapped<T:Quote>(T);
        impl<T:Quote> Wrapped<T> {
            fn new(v:T)->Self {Self(v)}
        }
        impl<X:Quote> Quote for Wrapped<X> {
            fn cost(&self)->u32 {self.0.cost()+1}
        }
        impl Quote for Base {
            fn cost(&self)->u32 {self.0}
        }
        mod api {pub trait Value {fn cost(&self)->u32;}}
        struct Base(u32);
        impl Base {fn price(self)->u32 {self.cost()}}
        fn evaluate<T:Quote>(v:T)->u32 {Quote::cost(&v)}
        fn base()->Base {Base(4)}
        #[contract]pub fn run()->bool ensures{result}{
            let x=Wrapped::new(Wrapped(Base(4)));
            evaluate(x)==6 && <Base as api::Value>::cost(&Base(3))==3 &&
                Quote::cost(&base())==4 && Base(1).price()==1
        }
    "#;
    model(body);
    let error = diagnostic(&body.replace("Wrapped(Base(4))", "Wrapped(4u32)"));
    assert!(error.contains("does not implement"), "{error}");
}

#[test]
fn constructors_and_aliases_select_their_owners_before_evaluation() {
    model(
        r#"
        enum State { Ready, Paused(u32) }
        struct Meter(u32);
        impl Meter { fn new(v:u32)->Self {Self(v)} }
        trait Score { fn score(self)->u32; }
        impl Score for Meter {fn score(self)->u32 {self.0}}
        impl Score for State {
            fn score(self)->u32{match self{State::Ready=>1,State::Paused(n)=>n}}
        }
        enum Maybe<T>{Some(T),Empty}
        impl<T> Maybe<T>{fn new(value:T)->Self{Self::Some(value)}}
        type Alias<T>=Maybe<T>;
        type Value<T>=Alias<T>;
        fn exists<T>(v:Value<T>)->bool{match v{Value::Some(_)=>true,Value::Empty=>false}}
        #[contract]pub fn run()->bool ensures{result}{
            let item=Value::Some(1u32);
            let other=Value::<u64>::new(8);
            let none=Value::<bool>::Empty;
            let mut attempts=0u32;
            let fee=Score::score(Meter::new({attempts+=1;9}));
            exists(item) && exists(other) && !exists(none) && attempts==1 && fee==9 &&
                Score::score(State::Ready)==1 && Score::score(State::Paused(7))==7
        }
    "#,
    );
    for alias in ["type Loop<T>=Loop<T>;", "type Loop<T>=(T,T);"] {
        let body =
            format!("enum Dummy{{A}} {alias} #[contract]pub fn run(){{let x=Loop::Missing;}}");
        let error = diagnostic(&body);
        assert!(
            error.contains("concrete type arguments"),
            "{alias}: {error}"
        );
    }
}

#[test]
fn contract_and_value_implementations_are_independent_of_declaration_order() {
    for impls in [
        "impl Rule for Test{} impl Rule for Meter{}",
        "impl Rule for Meter{} impl Rule for Test{}",
    ] {
        model(&format!(
            r#"
            trait Rule {{fn cap()->u32{{7}}}}
            struct Meter(u32);
            #[contract]pub struct Test;
            {impls}
            #[contractimpl]impl Test {{
                pub fn f()->u32 ensures{{result==14}}{{Self::cap()+Meter::cap()}}
            }}
        "#
        ));
    }
}

#[test]
fn projections_use_the_instantiated_owner_and_do_not_enter_the_wire_spec() {
    let source = include_str!("../../parity/slots/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/slots/contract.rt"));
    model(
        source
            .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
            .unwrap(),
    );
    let module = compile_unverified(source).unwrap();
    assert_eq!(module.wasm, compile_unverified(reference).unwrap().wasm);
    let metadata = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(metadata.functions.len(), 2);
    assert_eq!(metadata.specification.len(), 2);
}

#[test]
fn two_bounds_with_the_same_member_need_qualified_projections() {
    let body = r#"
        struct Note(u32);
        trait Score {
            type Value;
            fn score(&self) -> Self::Value;
        }
        trait Open {
            type Value;
            fn open(&self) -> Self::Value;
        }
        impl Score for Note {
            type Value = u32;
            fn score(&self) -> <Self as Score>::Value { self.0 }
        }
        impl Open for Note {
            type Value = bool;
            fn open(&self) -> bool { self.0 != 0 }
        }
        fn parts<T>(value:T)->(<T as Score>::Value, <T as Open>::Value) where T:Score+Open{
            let count:<T as Score>::Value=value.score();
            (count,value.open())
        }
        #[contract]pub fn run()->bool ensures{result}{
            let (n,active)=parts(Note(7)); n==7 && active
        }
    "#;
    model(body);
    let error = diagnostic(&body.replace("<T as Score>::Value", "T::Value"));
    assert!(error.contains("type"), "{error}");
}

#[test]
fn nested_projected_types_preserve_const_parameters_and_owner_names() {
    model(
        r#"
        mod rules { pub trait Source {type Data;fn read(self)->Self::Data;} }
        use crate::rules::Source as Source;
        struct Packet<T,const N:usize>([T;N]);
        impl<X,const M:usize> Source for Packet<X,M>{
            type Data=[X;M];
            fn read(self)->[X;M]{self.0}
        }
        fn decode<T:Source>(value:T)->Option<T::Data>{Some(value.read())}
        fn two<T:Source<Data=[u32;2]>>(value:T)->u32 {value.read()[1]}
        #[contract]pub fn run()->bool ensures{result}{
            let flags=decode(Packet([true,false,true])).unwrap();
            flags[0] && !flags[1] && two(Packet([1u32,7]))==7
        }
    "#,
    );
}

#[test]
fn a_projected_name_is_not_a_generic_parameter_in_the_callers_scope() {
    model(
        r#"
        struct T(u32);
        struct Request(u32);
        trait Convert{type Out;fn make(self)->Self::Out;}
        impl Convert for Request{
            type Out=T;
            fn make(self)->T{T(self.0)}
        }
        fn convert<T:Convert>(v:T)->T::Out{v.make()}
        #[contract]pub fn run()->bool ensures{result}{
            let t:T=convert(Request(8)); t.0==8
        }
    "#,
    );
}

#[test]
fn associated_equality_is_checked_even_if_the_helper_ignores_the_receiver() {
    let body = r#"
        struct Packet<T>(T);
        trait Source {type Data;}
        impl<X> Source for Packet<X>{type Data=X;}
        fn accept<T:Source<Data=u32>>(_packet:T)->bool{true}
        #[contract]pub fn run()->bool ensures{result}{accept(Packet(7u32))}
    "#;
    model(body);
    for (from, to, reason) in [
        ("7u32", "true", "requires Source::Data"),
        ("Data=u32", "Missing=u32", "unknown associated type"),
        ("Data=u32", "u32", "local bound"),
        ("Data=u32", "Data=u32,Data=u32", "local bound"),
        ("Data=u32", "", "local bound"),
    ] {
        let err = diagnostic(&body.replace(from, to));
        assert!(err.contains(reason), "{to}: {err}");
    }
}

#[test]
fn associated_members_must_be_concrete_complete_and_private() {
    for (decl, body, reason) in [
        ("type Item;", "", "missing associated type"),
        ("", "type Item=u32;", "unknown associated type"),
        ("type Item; type Item;", "type Item=u32;", "unique type"),
        ("type Item<T>;", "type Item=u32;", "unique type"),
        ("type Item;", "type Item<X>=X;", "one type"),
        ("type Item;", "type Item=u32;type Item=u32;", "one type"),
        ("type Item;", "type Item=Missing;", "unknown Soroban type"),
        (
            "type Item;fn read(&self)->Self::Item;",
            "type Item=u32;fn read(&self)->bool{true}",
            "does not match",
        ),
    ] {
        let body=format!("trait Rule{{{decl}}} struct Cell(u32); impl Rule for Cell{{{body}}} #[contract]pub fn run(){{}}");
        let err = diagnostic(&body);
        assert!(err.contains(reason), "{body}: {err}");
    }
    for (source,reason) in [
        ("#[contracttrait]trait Rule{type Item;}","unique type"),
        ("trait Rule{type Item;} #[contract]pub struct Test; impl Rule for Test{type Item=u32;} #[contractimpl]impl Test{pub fn run(){}}","private local"),
    ] {
        let err=diagnostic(source);
        assert!(err.contains(reason),"{source}: {err}");
    }
}

#[test]
fn projected_types_are_checked_between_arguments_and_as_static_call_receivers() {
    let source = r#"
        trait Source {
            type Data;
            fn read(&self)->Self::Data;
        }
        struct Count(u32);
        struct Flag(bool);
        impl Source for Count {
            type Data=u32;
            fn read(&self)->Self::Data{
                Self::Data::saturating_add(self.0,1)
            }
        }
        impl Source for Flag {
            type Data=bool;
            fn read(&self)->Self::Data { self.0 }
        }
        fn pair<L:Source,R:Source<Data=L::Data>>(a:L,b:R)->(L::Data,R::Data){
            (a.read(),b.read())
        }
        #[contract]pub fn run()->bool ensures{result}{
            let (first,last)=pair(Count(2),Count(3));
            first==3 && last==4
        }
    "#;
    model(source);
    let err = diagnostic(&source.replace("Count(3)", "Flag(true)"));
    assert!(err.contains("requires Source::Data"), "{err}");
}

#[test]
fn private_pricing_policy_uses_the_bound_output_type_in_the_body_and_signature() {
    let source = r#"
        enum Policy { Fixed, Metered }
        trait Rate {
            type Value;
            fn price(self, value:Self::Value)->Self::Value;
        }
        impl Rate for Policy {
            type Value=u32;
            fn price(self, value:u32)->Self::Value {
                match self {Self::Fixed=>5,Self::Metered=>value}
            }
        }
        fn quote<T:Rate<Value=u32>>(policy:T,units:u32)->T::Value{
            policy.price(units)
        }
        #[contract]pub fn charge(units:u32)->u32 ensures{result==units.max(5)} {
            let policy=if units>5{Policy::Metered}else{Policy::Fixed};
            quote(policy,units)
        }
    "#;
    model(source);
    let bad = proof_error(&source.replace("result==units.max(5)", "result>5"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn projection_paths_respect_qualified_owners_and_late_argument_inference() {
    let body = r#"
        trait Scale { type Units; fn read(self)->Self::Units; }
        struct Meter(u32);
        impl Scale for Meter {
            type Units=u32;
            fn read(self)->u32 { self.0 }
        }
        fn bump<T:Scale<Units=u32>>(delta:u32,value:T)->T::Units {
            T::Units::saturating_add(delta,value.read())
        }
        #[contract]pub fn run()->bool ensures{result}{bump(5,Meter(3))==8}
    "#;
    model(body);
    for invalid in [
        "<T>::Scale::Units",
        "<(T,T) as Scale>::Units",
        "<T as Other>::Units",
        "T::Missing",
        "T::Units<u32>",
    ] {
        let error = diagnostic(&body.replace("->T::Units", &format!("->{invalid}")));
        assert!(error.contains("type"), "{invalid}: {error}");
    }
    let err = diagnostic(
        &body
            .replace("(delta:u32,value:T)", "(value:T,delta:u32)")
            .replace("(5,Meter(3))", "(3u32,5)"),
    );
    assert!(err.contains("does not implement Scale"), "{err}");
}

#[test]
fn concrete_qualified_type_aliases_use_the_correct_owner_and_expansion_budget() {
    let body = r#"
        struct Balance(u32);
        type Owner=Balance;
        trait Vault { type Units; }
        impl Vault for Balance{type Units=u32;}
        type Units=<Owner as Vault>::Units;
        fn double(x:Units)-><Balance as Vault>::Units { x.saturating_mul(2) }
        #[contract]pub fn run()->bool ensures{result}{ double(3)==6 }
    "#;
    model(body);
    for (from, to, reason) in [
        ("Owner as Vault", "u32 as Vault", "unsupported Soroban type"),
        (
            "Owner as Vault",
            "Owner as Missing",
            "unsupported Soroban type",
        ),
        (
            "<Owner as Vault>::Units",
            "<Owner as Vault>::Other",
            "unsupported Soroban type",
        ),
        (
            "type Units=u32",
            "type Units=<Balance as Vault>::Units",
            "recursive or excessively large",
        ),
    ] {
        let error = diagnostic(&body.replace(from, to));
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn private_associated_methods_keep_obligations_on_the_public_entry() {
    let body = r#"
        trait Successor { type Item; fn next(value:Self::Item)->Self::Item; }
        struct Count(u32);
        impl Successor for Count{
            type Item=u32;
            fn next(value:u32)->u32
                ensures{result==Self::Item::saturating_add(value,1)}
            {
                value.saturating_add(1)
            }
        }
        #[contract]pub fn run(value:u32)->u32 ensures{result>=value}{
            Count::next(value)
        }
    "#;
    let error = diagnostic(body);
    assert!(error.contains("public entry"), "{error}");
    let public = body
        .replace("ensures{result==Self::Item::saturating_add(value,1)}", "")
        .replace("result>=value", "result==value.saturating_add(1)");
    model(&public);
    let bad = public.replace("value.saturating_add(1)\n", "value\n");
    let error = proof_error(&bad);
    assert!(error.contains("ensures"), "{error}");
}
