//! Local sums use numeric tags, never Soroban wire union symbols.
use crate::{diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

#[test]
fn ticket_variants_are_private_and_preserve_the_public_signature() {
    let source = include_str!("../../parity/tickets/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/tickets/contract.rt"));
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
fn inactive_bool_payloads_never_constrain_an_amount_in_another_case() {
    let body = r#"
        enum Prize {Flag(bool), Amount(u32)}
        #[contract]pub fn run(flag:bool,amount:u32)->u32
            ensures{result==if flag{1}else{amount}} {
            let v=if flag { Prize::Flag(true) } else { Prize::Amount(amount) };
            match v {
                Prize::Flag(enabled) => if enabled {1}else{0},
                Prize::Amount(n) => n,
            }
        }
    "#;
    for declaration in ["", "#[contracttype]"] {
        let source = format!("{declaration} {body}");
        model(&source);
        let bad = source.replace("result==if flag{1}else{amount}", "result<=1");
        let err = proof_error(&bad);
        assert!(err.contains("ensures"), "{declaration}: {err}");
    }
}

#[test]
fn tuple_record_and_nested_payloads_observe_source_evaluation_order() {
    model(
        r#"
        #[derive(Clone,Copy)]struct Item<T>{cost:T}
        enum Tags{Empty, Pair(u32,u32,u32), Item{item:Item<u32>,used:bool}}
        type Row=Tags;
        enum Batch { One(Tags), Paired((Tags,Tags)), Many([Tags;2]), Status(Result<u32,Error>) }
        fn score(b:Batch)->u32 {
            match b {
                Batch::One(Tags::Item{item:Item{cost},used:true})=>cost,
                Batch::One(Tags::Pair(first,..,last))=>first+last,
                Batch::One(Tags::Empty)=>0,
                Batch::One(Tags::Item{..})=>1,
                Batch::Paired((Tags::Empty,Tags::Pair(_,second,..)))=>second,
                Batch::Many([Tags::Pair(..),Tags::Empty])=>7,
                Batch::Status(Ok(n))=>n,
                _=>9,
            }
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut x=0u32;
            let row=Row::Item{used:{x+=1;x==1},item:{x+=1;Item{cost:x}}};
            x==2 && score(Batch::One(row))==2 &&
                score(Batch::One(Row::Pair(8,3,4)))==12 &&
                score(Batch::Paired((Row::Empty,Row::Pair(1,5,3))))==5 &&
                score(Batch::Many([Row::Pair(0,0,0),Row::Empty]))==7 &&
                score(Batch::Status(Ok(6)))==6
        }
        "#,
    );
}

#[test]
fn borrowed_aliases_write_back_to_the_current_payload_and_early_exits() {
    let source = r#"
        #[derive(Default)]enum Ticket {#[default] Void, OnHold(u32),Open{left:u32,attempts:u32}}
        impl Ticket{
            fn update(&mut self,n:u32)->Option<u32>{
                match self{
                    Self::Open{left,attempts}=>{
                        *attempts+=1;
                        *left=left.checked_sub(n)?;
                        *attempts+=1;
                        Some(*left)
                    }
                    Self::OnHold(balance)=>Some(*balance),
                    Self::Void=>None,
                }
            }
            fn cost(&self)->u32{
                match self{
                    Self::Open{left,..}=>*left,
                    Self::OnHold(balance)=>*balance,
                    Self::Void=>0,
                }
            }
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut ticket=Ticket::Open{left:5,attempts:0};
            let first=ticket.update(2);
            let second=ticket.update(8);
            let attempts=match &ticket{Ticket::Open{attempts:&n,..}=>n,_=>0};
            if let Ticket::Open{left,attempts}= &mut ticket{
                *attempts+=1;
                *left+=*attempts;
            }
            let mut hold=Ticket::OnHold(4);
            if let Ticket::OnHold(ref mut n)=hold{*n+=1;}
            let flag=match hold{Ticket::OnHold(ref n)=>*n==5,_=>false};
            let empty:Ticket=Default::default();
            first==Some(3)&&second.is_none()&&attempts==3&&ticket.cost()==7&&flag&&empty.cost()==0
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("ticket.cost()==7", "ticket.cost()==8"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn generic_traits_and_methods_can_consume_nested_local_enums() {
    model(
        r#"
        #[derive(Default,Clone,Copy)]#[repr(u32)]
        enum Code { #[default] New, Complete=7,Voided }
        trait Numeric{fn number(&self)->u32;}
        impl Numeric for Code {
            fn number(&self)->u32{*self as u32}
        }
        struct Boxed<T>(T);
        impl<T: Numeric> Boxed<T>{
            fn number(&self)->u32{self.0.number()}
        }
        enum Task{Tag(Code),Bonus(u32),None}
        impl Numeric for Task {
            fn number(&self)->u32{
                match self {
                    Self::Tag(code)=>code.number(),
                    Self::Bonus(extra)=>*extra,
                    Self::None=>0,
                }
            }
        }
        fn id<T: Copy>(t:T)->T{t}
        #[contract]pub fn run()->bool ensures{result}{
            let n:Code=Default::default();
            let item=Boxed(Task::Tag(id(Code::Voided)));
            let task=Task::Bonus(6);
            let alias=Task::None;
            let v=Some(Code::Complete);
            n.number()==0 && item.number()==8 && task.number()==6 && alias.number()==0 &&
                match v { Some(Code::Complete)=>true, Some(Code::Voided|Code::New)=>false, None=>false }
        }
        "#,
    );
}

#[test]
fn guards_or_patterns_and_let_else_preserve_numeric_discriminants() {
    let source = r#"
        enum Level {Pending=3,Standard,Priority=90,Special}
        enum Quota {Level(Level),Other(u32)}
        type Plan=Level;
        fn enabled(level:Level)->bool{
            match level {
                Plan::Priority|Level::Special=>true,
                Level::Pending|Level::Standard=>false,
            }
        }
        fn price(n:u32)->u32{
            let v=if n==2 {Quota::Other(5)} else {Quota::Level(Plan::Standard)};
            let Quota::Level(tier)=v else{return 9};
            match tier{
                Level::Standard if n==1=>10,
                _=>tier as u32,
            }
        }
        #[contract]pub fn run()->bool ensures{result}{
            enabled(Plan::Priority)&&enabled(Level::Special)&&!enabled(Plan::Pending)&&
                price(0)==4 && price(1)==10 && price(2)==9
        }
    "#;
    model(source);
    let err = diagnostic(&source.replace(
        "Level::Pending|Level::Standard=>false,",
        "Level::Pending=>false,",
    ));
    assert!(err.contains("exhaustive"), "{err}");
}

#[test]
fn owner_identity_shape_and_fields_are_checked_before_lowering() {
    let prefix = r#"
        enum Ticket{None, Pair(u32,u32), Item{amount:u32,flag:bool}}
        enum Other{None}
        type Alias=Ticket;
    "#;
    for (statement, why) in [
        ("let t=Ticket::None();", "constructor shape"),
        ("let t=Ticket::Pair;", "constructor shape"),
        ("let t=Ticket::Pair(1);", "expects 2"),
        ("let t=Ticket::Item(1,true);", "constructor shape"),
        ("let t=Ticket::Item{flag:true};", "expects 2"),
        ("let t=Ticket::Item{amount:1,amount:2};", "duplicate field"),
        ("let t=Ticket::Item{amount:1,typo:false};", "unknown field"),
        ("let t=Ticket::Pair{0:1,1:2};", "record variant"),
        ("let t=Ticket::Item{amount:1,..t};", "record variant"),
        ("let t=Ticket::None as u32;", "invalid conversion"),
        ("if let Other::None=t{}", "expected a variant of Ticket"),
        ("if let Ticket::Missing=t{}", "expected a variant of Ticket"),
        ("if let Ticket::Pair=t{}", "declared pattern shape"),
        ("if let Ticket::Pair(a)=t{}", "expects 2"),
        ("if let Ticket::Pair(..,..)=t{}", "invalid rest"),
        ("if let Ticket::Item{typo,..}=t{}", "unknown variant field"),
        ("if let Ticket::Item{flag}=t{}", "expects 2"),
        (
            "if let Ticket::Item{flag,flag:x}=t{}",
            "duplicate variant field",
        ),
        ("if let Ticket::Pair(&n,..)=t{}", "shared field pattern"),
        ("if let Ticket::Pair(ref n,..)=&t{}", "use ref on an owned"),
        ("if let Ticket::Pair(mut n,..)=&t{}", "omit mut"),
        (
            "if let Ticket::Pair(n,..)|Alias::Pair(_,n)=&mut t{}",
            "split alternative",
        ),
        (
            "if let Ticket::Pair(n @ 0,..)=&mut t{}",
            "before destructuring",
        ),
        (
            "if let Ticket::Pair(n,..)=&mut t{let x=t;}",
            "already mutably borrowed",
        ),
        (
            "match t{Ticket::None=>{},Alias::None=>{},_=>{}}",
            "duplicate match arm",
        ),
    ] {
        let src =
            format!("{prefix} #[contract]pub fn run(){{let mut t=Ticket::Pair(1,2);{statement}}}");
        let err = diagnostic(&src);
        assert!(err.contains(why), "{statement}: {err}");
    }
}

#[test]
fn private_enum_declarations_require_an_unambiguous_finite_layout() {
    for (declaration, reason) in [
        ("enum E{}", "nonempty local enum"),
        ("enum E<'a>{Some(&'a u32),None}", "owned value"),
        ("enum E{A,A}", "duplicate variant A"),
        ("enum E{A=7,B=7}", "duplicate enum value"),
        ("enum E{A=4294967295,B}", "overflows u32"),
        ("enum E{A=1,B(u32)}", "fieldless local enum"),
        ("enum E{A{a:u32,a:u32}}", "duplicate or attributed field"),
        ("enum E{A(Missing)}", "unknown Soroban type"),
        ("enum E{A(Option<E>)}", "recursive"),
        ("struct Node{entry:E} enum E{A(Node)}", "recursive"),
        ("#[derive(Default)]enum E{A}", "mark the default"),
        ("enum E{#[default]A}", "one unit variant"),
        (
            "#[derive(Default)]enum E{#[default]A(u32)}",
            "one unit variant",
        ),
        (
            "#[derive(Default)]enum E{#[default]A,#[default]B}",
            "one unit variant",
        ),
    ] {
        let src = format!("{declaration} #[contract]pub fn run(){{}}");
        let err = diagnostic(&src);
        assert!(err.contains(reason), "{declaration}: {err}");
    }
}

#[test]
fn local_sums_cannot_escape_any_abi_boundary() {
    for tail in [
        "#[contract]pub fn bad(v:State){}",
        "#[contract]pub fn bad()->Option<State>{None}",
        "#[contracttype]enum Public{Data(State)} #[contract]pub fn run(){}",
        "#[contracttype]struct Holder{state:State} #[contract]pub fn run(){}",
        "#[instance]static V:State; #[contract]pub fn run(){}",
        "#[contract]pub fn bad(e:Env)->Val{State::Ready.into_val(&e)}",
        "#[contract]pub fn bad(e:Env)->Bytes{State::Open(2).to_xdr(&e)}",
        "#[contract]pub fn bad(e:Env){e.storage().instance().set(&1u32,&State::Ready)}",
    ] {
        let src = format!("enum State {{Ready,Open(u32)}} {tail}");
        let err = diagnostic(&src);
        assert!(err.contains("enum State is local"), "{tail}: {err}");
    }
}

#[test]
fn imported_variants_retain_the_owner_through_reexports_and_globs() {
    model(
        r#"
        mod core_types {
            pub enum Stage { Dormant, Loaded(u32), Named{amount:u32} }
            pub use Stage::{Dormant as Idle, Loaded as Open};
        }
        use crate::core_types::{Idle, Open, Stage as State};
        use crate::core_types::Stage::Named;
        mod actions {
            use crate::core_types::Stage;
            use crate::core_types::Stage::*;
            pub fn amount(v:Stage)->u32{
                match v { Dormant=>0, Loaded(n)|Named{amount:n}=>n }
            }
        }
        #[contracttype]enum Wire { Empty, Value(u32) }
        use Wire::{Value as Present,Empty};
        #[contract]pub fn run()->bool ensures{result}{
            let a=Open(3);
            let b=Named{amount:5};
            let e=Idle;
            let v=Present(2);
            let n=match v{Present(n)=>n,Empty=>0};
            let fresh=match e{Idle=>true,_=>false};
            n==2 && fresh && actions::amount(a)==3 && actions::amount(b)==5 &&
                actions::amount(State::Dormant)==0
        }
        "#,
    );
    for (imports, why) in [
        ("use State::Invalid;", "supported SDK or local"),
        ("use State::*; use Other::*;", "ambiguous glob"),
    ] {
        let source=format!("enum State{{Ready}} enum Other{{Ready}} {imports} #[contract]pub fn run(){{ let v=Ready; }}");
        let err = diagnostic(&source);
        assert!(err.contains(why), "{source}: {err}");
    }
}

#[test]
fn generic_and_heap_recursive_values_stay_out_of_the_sdk_signature() {
    let source = include_str!("../../parity/parcels/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/parcels/contract.rt"));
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
fn generic_sum_constructors_bind_aliases_methods_callbacks_and_patterns() {
    let source = r#"
        #[derive(Clone,Copy,Default)]
        enum Choice<T> { #[default] Empty, Value(T), Flagged{value:T, active:bool} }
        type Maybe<T>=Choice<T>;
        type Count=Maybe<u32>;
        impl<T:Copy> Choice<T> {
            fn value(&self, fallback:T)->T{
                match self{
                    Self::Value(value)=>*value,
                    Self::Flagged{value,active:true}=>*value,
                    _=>fallback,
                }
            }
            fn update(&mut self,x:T){
                if let Self::Value(v)=self{*v=x;}
            }
            fn item(x:T)->Self { Self::Value(x) }
        }
        trait Enabled { fn enabled(&self)->bool; }
        impl<T:Copy> Enabled for Choice<T>{
            fn enabled(&self)->bool {match self {Self::Empty=>false,_=>true}}
        }
        fn project<T:Copy>(choice:Choice<T>,fallback:T)->T{choice.value(fallback)}
        fn copy<T:Copy+Enabled>(t:T)->T{t}
        #[contract]pub fn run()->bool ensures{result}{
            let mut stored=Maybe::Value(7u32);
            stored.update(9);
            let n=Count::item(5);
            let changed=copy(stored);
            let yes=Choice::Value::<bool>(true);
            let active=Maybe::<u32>::Flagged{active:true,value:4};
            let empty:Choice<u32>=Default::default();
            let missing=Choice::<bool>::default();
            let callback=Some(yes).as_ref().map(Enabled::enabled).unwrap();
            let valid=match stored {Maybe::<u32>::Value(v)=>v==9,_=>false};
            valid && callback && project(changed,0)==9 && project(n,0)==5 &&
                project(active,0)==4 && !empty.enabled() && !missing.enabled() &&
                <Count as Enabled>::enabled(&stored) && Enabled::enabled(&yes)
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("v==9", "v==7"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn generic_enum_type_arguments_and_const_parameters_do_not_cross_instances() {
    model(
        r#"
        enum Packet<T,const N:usize> {Empty, Values([T;N])}
        impl<T:Copy,const N:usize> Packet<T,N> {
            fn first(self, fallback:T)->T {
                match self {Self::Values(row)=>row[0], Self::Empty=>fallback}
            }
        }
        fn read<T:Copy,const N:usize>(packet: Packet<T,N>, fallback:T)->T{
            packet.first(fallback)
        }
        enum State<const N:u32> {Waiting=4,Ready=8}
        #[contract]pub fn run()->bool ensures{result}{
            let yes=Packet::Values([true,false]);
            let no=Packet::<u32,1>::Empty;
            let timed=State::<7>::Ready;
            let word=Some(timed).unwrap();
            let packed=Some(Packet::Values([4u32,7,8])).unwrap();
            read(yes,false) && read(no,6)==6 && read(packed,0)==4 && (word as u32)==8
        }"#,
    );
}

#[test]
fn generic_enum_layout_errors_do_not_reach_codegen_or_the_sdk() {
    let prelude = r#"
        enum Choice<T>{Empty, Item(T)}
        type Count=Choice<u32>;
        type Fixed<T>=Choice<Option<T>>;
    "#;
    for (tail,reason) in [
        ("#[contract]pub fn run(){let _=Choice::Empty;}","cannot infer"),
        ("#[contract]pub fn run(){let _=Choice::<u32>::Item::<u32>(3);}","only once"),
        ("#[contract]pub fn run(){let _=Count::Item::<u32>(3);}","concrete arguments"),
        ("#[contract]pub fn run(){let c=Choice::Item(true); if let Choice::<u32>::Item(n)=c{}}","conflicting"),
        ("#[contract]pub fn run(){let c:Choice<u32>=Choice::Item(true);}","U32"),
        ("#[contract]pub fn run(){let _=Choice::<u32>::default();}","no derived default"),
        ("#[contract]pub fn run(){let _=Choice::<u32>::default(1);}","default()"),
        ("#[contract]pub fn run(){let _=Fixed::Item(3);}","concrete type arguments"),
        ("#[contract]pub fn bad(x:Count){}","generic enum Choice is local"),
        ("#[contract]pub fn bad(e:Env)->Val{Choice::Item(7u32).into_val(&e)}","generic enum Choice is local"),
        ("#[contracttype]struct Public{v:Count} #[contract]pub fn run(){}","generic enum Choice is local"),
        ("#[contracttype]enum Wire<U>{Item(U)} #[contract]pub fn run(){}","concrete enum"),
        ("enum E<T:NoSuch>{V(T)} #[contract]pub fn run(){}","unsupported generic bound"),
        ("impl<T> Choice<T>{fn Empty()->Self{Self::Empty}} #[contract]pub fn run(){}","conflicts with enum constructor"),
        ("enum E{Member(Choice<E>)} #[contract]pub fn run(){}","recursive"),
        ("enum E<T>{Member(T,Option<Self>)} #[contract]pub fn run(){let x=E::<u32>::Member(1,None);}","recursive"),
    ]{
        let src=format!("{prelude} {tail}");
        let err=diagnostic(&src);
        assert!(err.contains(reason),"{tail}: {err}");
    }
}

#[test]
fn ambiguous_imported_tags_do_not_bind_new_wildcards_and_specs_are_pure() {
    for (source, reason) in [
        ("enum Status{Ready,Closed} enum Other{Ready} use Status::*; use Other::*; #[contract]pub fn run()->bool{match Status::Closed{Ready=>true,_=>false}}","ambiguous glob"),
        ("enum E{Open(u32)} #[contract]pub fn run()->bool ensures { match E::Open(1){ E::Open(ref mut a)=>true } }{true}","mutable views"),
        ("enum E{Open(u32)} #[contract]pub fn run(){let _=E::default();}","no derived default"),
        ("enum E{Open(u32)} #[contract]pub fn run(){let _=E::Open::<u32>(1);}","expected 0 generic arguments"),
        ("enum E{Open(u32)} #[contract]pub fn run(){let t=E::Open(0);if let E::default=t{}}","expected a variant"),
    ]{
        let err=diagnostic(source);
        assert!(err.contains(reason),"{source}: {err}");
    }
}
