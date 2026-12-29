mod alloc;
mod boxed;
mod captures;
mod enums;
mod guarded;
mod products;
mod traits;

use crate::{diagnostic, model, proof_error};

fn record(body: &str) -> String {
    format!(
        r#"
    #[contracttype] #[derive(Clone, Copy)]
    pub struct Meter {{ pub total:u32, pub delta:u32 }}
    impl Meter {{
        pub fn new(v:u32)->Self {{ Self{{total:v,delta:1}} }}
        fn read(&self)->u32{{self.total}}
        pub fn bump(&mut self,n:u32)->u32{{
            self.total+=n;
            self.read()
        }}
        fn scale(mut self, factor:u32)->Self{{self.total*=factor;self}}
        fn into_total(self)->u32{{self.total}}
    }}
    #[contract]pub struct Test;
    #[contractimpl]impl Test {{
        {body}
    }}
    "#
    )
}

#[test]
fn same_name_selects_the_concrete_value_impl() {
    let body = r#"
    #[contracttype] #[derive(Clone)]
    pub struct Count(pub u32);
    impl Count{
        fn read(&self)->u32{self.0}
        fn new(n:u32)->Self{Self(n)}
        fn take(self)->u32{self.read()}
    }
    "#
    .to_string()
        + &record(
            r#"
      pub fn read()->bool ensures{result}{
        let mut a=Meter::new(5);
        let b=Count::new(11);
        let c=a.scale(2);
        let updated=a.bump(a.read());
        a.read()==10 && updated==10 && c.into_total()==10 && b.take()==11 &&
            Meter::read(&a)==10 && Meter::new(1).bump(2)==3 && a.scale(2).read()==20
      }
    "#,
        );
    model(&body);
}

#[test]
fn projections_keep_a_single_evaluation_and_write_back_on_early_exit() {
    let body = r#"
      #[contracttype]struct Holder{cell:Meter}
      impl Meter{
        fn reduce(&mut self,n:u32)->Option<u32>{
          self.delta+=1;
          self.total=self.total.checked_sub(n)?;
          Some(self.total)
        }
      }
    "#
    .to_string()
        + &record(
            r#"
        pub fn run()->bool ensures{result}{
            let mut h=Holder{cell:Meter::new(4)};
            let a=h.cell.reduce(5);
            let mut data=[h.cell,Meter::new(7)];
            let mut calls=0u32;
            let _=data[{calls+=1;1usize}].bump(2);
            let p=&mut data[0];
            let b=p.bump(1);
            a.is_none() && h.cell.delta==2 && h.cell.total==4 && calls==1 && b==5 &&
                data[1].total==9 && data[0].total==5
        }
    "#,
        );
    model(&body);
    let error = proof_error(&record(
        r#"
        pub fn bad()->u32 ensures{result==4}{let mut a=Meter::new(4);a.bump(1);a.total}
    "#,
    ));
    assert!(error.contains("bad"), "{error}");
}

#[test]
fn receiver_updates_cross_qualified_calls_and_option_borrows() {
    model(&record(
        r#"
        pub fn run()->bool ensures{result}{
            let mut a=Some(Meter::new(7));
            let one=a.as_mut().unwrap().bump(3);
            let two=Meter::bump(a.as_mut().unwrap(),2);
            let mut t=Meter::new(8);
            let three=(&mut t).bump(4);
            one==10 && two==12 && three==12 && a.unwrap().read()==12 && t.read()==12
        }
    "#,
    ));
}

#[test]
fn names_and_mutability_are_checked_before_lowering() {
    for (expr, why) in [
        ("let a=Meter::new(2);a.bump(1);", "mutable local"),
        ("let a=Meter::new(2);(&a).bump(1);", "shared receiver"),
        (
            "let mut a=Meter::new(2);a.bump(a.bump(1));",
            "reserved receiver",
        ),
        ("let mut a=Meter::new(2);a.new(7);", "no receiver"),
        (
            "let t=Meter::new(1);t.read::<u32>();",
            "without type arguments",
        ),
        ("__rattle_method0(4);", "through its type"),
    ] {
        let e = diagnostic(&record(&format!("pub fn run(){{{expr}}}")));
        assert!(e.contains(why), "{expr} => {e}");
    }
    for (extra, why) in [
        ("impl Meter {fn read(self){}}", "duplicate method"),
        ("impl Meter {fn skip(self:Box<Self>){}}", "use self"),
        (
            "impl Meter {fn skip<T:Unknown>(self,x:T){}}",
            "unsupported generic bound",
        ),
        ("fn __rattle_method0(){}", "reserved method prefix"),
    ] {
        let e = diagnostic(&(record("pub fn run(){}") + extra));
        assert!(e.contains(why), "{extra} => {e}");
    }
}

#[test]
fn budget_guest_keeps_only_the_contract_type_and_two_exports() {
    use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
    let guest = include_str!("../parity/receivers/contract.rt");
    model(
        guest
            .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
            .unwrap(),
    );
    let interface =
        |source: &str| inspect_sdk_wasm(&compile_unverified(source).unwrap().wasm).unwrap();
    let actual = interface(guest);
    let baseline = interface(&crate::contract(
        r#"
       #[contracttype] #[derive(Clone)]
       pub struct Receipt { pub left:u32,pub attempts:u32 }
       #[contract] pub struct Receivers;
       #[contractimpl]impl Receivers {
           pub fn spend(value:u32,request:u32,cap:u32)->(Receipt,bool){
               (Receipt{left:value,attempts:cap},request==0)
           }
           pub fn grant(receipt:Receipt,extra:u32)->Receipt{receipt}
       }
    "#,
    ));
    assert_eq!(actual.specification, baseline.specification);
    assert_eq!(actual.functions, baseline.functions);
}

#[test]
fn local_records_support_defaults_narrow_fields_patterns_and_aliases() {
    model(
        r#"
        #[derive(Clone, Copy, Default)] struct Flags { bits:u8, used:bool }
        #[derive(Clone, Copy)] struct Small(u8);
        impl Small {
            fn bits(self)->u8{let Self(n)=self;n}
        }
        type Switch=Flags;
        impl Flags {
            fn set(&mut self,n:Small){self.bits=n.bits();self.used=true;}
            fn read(self)->bool{
                let Self{bits,used}=self;
                used && bits==9
            }
        }
        #[contract]pub fn check()->bool ensures{result}{
            let mut state:Switch=Flags::default();
            state.set(Small(9));
            let copy=Flags{..state};
            let n=match Small(4){Small(x)=>x};
            copy.read() && state.read() && n==4
        }
    "#,
    );
}

#[test]
fn local_records_never_cross_an_sdk_boundary() {
    for tail in [
        "#[contract]pub fn read(x:Settings)->u32{x.id}",
        "#[contract]pub fn bad()->Option<Settings>{None}",
        "#[contract]pub fn bad()->(u32,Vec<Settings>){unimplemented!()}",
        "#[contracttype]struct Other{data:Settings} #[contract]pub fn noop(){}",
        "#[contractevent]struct Event{data:Settings} #[contract]pub fn noop(){}",
        "#[contract]pub fn bad(env:Env)->Val{let x=Settings{id:1};x.into_val(&env)}",
    ] {
        let error = diagnostic(&format!("struct Settings{{id:u32}} {tail}"));
        assert!(
            error.contains("plain Rust struct Settings is local"),
            "{tail} => {error}"
        );
    }
    let error = diagnostic("struct Wrap; #[contract]pub fn noop(){}");
    assert!(error.contains("concrete fields"), "{error}");
}

#[test]
fn self_paths_macros_enums_aliases_and_callbacks_use_the_declaring_type() {
    model(
        r#"
        #[contracttype]#[derive(Clone)]
        enum Action {Add(u32), Stop}
        impl Action {
            fn amount(self)->u32{
                match self{Self::Add(n)=>n, Self::Stop=>0}
            }
            fn check(n:u32)->bool{n>0}
            fn value(n:u32)->Self{
                assert!(Self::check(n));
                Self::Add(n)
            }
        }
        type Op=Action;
        #[contract]pub fn run()->bool ensures{result}{
            let one=Some(Op::value(4)).map(Op::amount).unwrap();
            let two=Action::Stop.amount();
            let three=Some(8u32).map(Action::value).unwrap().amount();
            one==4 && two==0 && three==8
        }
    "#,
    );
}

#[test]
fn the_environment_can_follow_a_receiver_on_both_call_paths() {
    let source = r#"
        struct Count(u32);
        impl Count {
            fn add(&mut self, env:&Env, n:u32) {self.0+=Self::pass(env,n);}
            fn pass(env:&Env, n:u32)->u32{n}
            fn amount<'a>(&'a self, env:&Env)->u32{Self::pass(env,self.0)}
        }
        #[contract]pub struct Test;
        #[contractimpl]impl Test {
            pub fn run(env:Env)->bool ensures{result}{
                let mut value=Count(4);
                value.add(&env,2);
                Count::add(&mut value,&env,3);
                Count::amount(&value,&env)==9 && value.amount(&env)==9
            }
        }
    "#;
    model(source);
    let e = diagnostic(&source.replace("Count::amount(&value,&env)", "Count::amount(&value)"));
    assert!(e.contains("followed by Env"), "{e}");
    let e = diagnostic(&source.replace("value.add(&env,2)", "value.add(&other,2)"));
    assert!(e.contains("Env argument"), "{e}");
}

#[test]
fn generic_associated_functions_and_mutable_receivers_share_type_inference() {
    model(
        r#"
        #[derive(Copy,Clone)]struct Count(u32);
        impl Count {
            fn identity<T>(value:T)->T {value}
            fn add_ref<T:Copy>(&self, item:T)->(u32,T) {(self.0,item)}
            fn change<T:Copy>(&mut self, target:&mut T, next:T)->T {
                self.0+=1;
                let old=*target;
                *target=next;
                old
            }
            fn width<const N:usize>(&self,values:[u32;N])->u32{N as u32}
        }
        #[contract]pub fn run()->bool ensures{result}{
            let value=Count::identity::<u32>(3);
            let mut n=Some(Count(value)).map(Count::identity).unwrap();
            let pair=n.add_ref::<u64>(9);
            let mut stored=1i64;
            let old=n.change(&mut stored,4);
            let before=Count::change::<i64>(&mut n,&mut stored,7);
            let size=n.width([5u32,9]);
            let b=Count::add_ref(&n,true);
            pair.0==3 && pair.1==9 && old==1 && before==4 && stored==7 &&
                size==2 && b.0==5 && b.1
        }
    "#,
    );
}

#[test]
fn nested_record_patterns_check_names_and_match_their_source_type() {
    let source = r#"
        struct Pair(u32,u32);
        struct Out { p:Pair, ok:bool }
        #[contract]pub fn run()->bool ensures{result}{
            let Out{p:Pair(a,b),ok}=Out{p:Pair(1,2),ok:true};
            let Pair(_,c)=Pair(3,4);
            a==1 && b==2 && ok && c==4
        }
    "#;
    model(source);
    for (pattern, why) in [
        ("Pair(a,a)", "duplicate binding"),
        ("Pair(a,0)", "irrefutable record binding"),
        ("Other(a,b)", "matching product pattern"),
    ] {
        let e = diagnostic(&source.replace("Pair(a,b)", pattern));
        assert!(e.contains(why), "{pattern} => {e}");
    }
}

#[test]
fn invalid_mutations_and_internal_function_names_cannot_bypass_dispatch() {
    for (expr, why) in [
        (
            "let x=Meter::new(1);let mut p:&Meter=&x;p.bump(1);",
            "shared receiver",
        ),
        ("Meter::__rattle_method0(1);", "through its type"),
        (
            "let x=Some(1u32);x.map(__rattle_method0);",
            "through its type",
        ),
        (
            "let mut t=Meter::new(1);t.ping(&mut t);",
            "reserved receiver",
        ),
        ("Some(4u32).map(Meter::clear);", "mutable place"),
        (
            "let mut t=Meter::new(1);t.check(t.bump(1));",
            "shared receiver",
        ),
        ("__rattle_method0(1);", "through its type"),
    ] {
        let source = record(&format!("pub fn run(){{{expr}}}"))
            + r#"
            impl Meter {
                fn ping(&mut self, other:&mut Meter) {other.total=1;}
                fn check(&self,n:u32)->bool{self.total==n}
                fn clear<T:Default>(value:&mut T){*value=T::default();}
            }
        "#;
        let e = diagnostic(&source);
        assert!(e.contains(why), "{expr} => {e}");
    }
}

#[test]
fn nested_array_and_field_receivers_preserve_the_enclosing_value() {
    let source = r#"
        #[derive(Copy,Clone)] struct Badge(u32);
        impl Badge {
            fn bump(&mut self, n:u32)->u32{self.0+=n;self.0}
            fn read(&self)->u32{self.0}
        }
        struct Shelf{cells:[Badge;2],unused:Badge}
        struct Ledger{row:Shelf}
        #[contract] pub fn run()->bool ensures{result}{
            let mut book=Ledger{row:Shelf{cells:[Badge(2),Badge(5)],unused:Badge(9)}};
            let mut calls=0u32;
            let a=book.row.cells[{calls+=1;1usize}].bump(3);
            let b=book.row.unused.bump(1);
            let m=&mut book.row.cells[0];
            let c=(*m).bump(4);
            let d=(*m).read();
            a==8 && b==10 && c==6 && d==6 && calls==1 &&
               book.row.cells[1].read()==8 && book.row.unused.read()==10
        }
    "#;
    model(source);
    let e = diagnostic(&source.replace("].bump(3)", "].bump(book.row.unused.bump(3))"));
    assert!(e.contains("reserved receiver"), "{e}");
}

#[test]
fn returned_references_update_their_owners_and_temporary_generics_are_resolved() {
    let src = r#"
        struct Flag(u32);
        struct Row{flag:Flag}
        impl Flag{
            fn read(&self)->u32{self.0}
            fn set<T>(&mut self,n:u32,value:T)->T{self.0=n;value}
            fn min(&self,n:u32)->u32{self.0.min(n)}
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut list=[Flag(5),Flag(6)];
            let first=list.get_mut(0).unwrap().set(7,1u32);
            let mut row=Some(Row{flag:Flag(9)});
            let second=row.as_mut().unwrap().flag.set(11,2u32);
            let mut optional:Option<Flag>=None;
            let third=optional.get_or_insert(Flag(0)).set(13,3u32);
            let last=Flag(1).set::<u32>(99,4);
            let number=17u32;
            first==1 && second==2 && third==3 && last==4 &&
                row.unwrap().flag.read()==11 && list[0].read()==7 &&
                optional.unwrap().min(17)==13 && number.min(1)==1
        }
    "#;
    model(src);
    let e = diagnostic(&src.replace("Flag(1).set::<u32>", "9u32.set::<u32>"));
    assert!(e.contains("no generic method"), "{e}");
}

#[test]
fn a_view_is_available_in_proof_clauses_and_a_non_view_is_rejected() {
    let source = r#"
        #[contracttype]struct Amount(u32);
        impl Amount {
            #[view]fn amount(&self)->u32{self.0}
        }
        #[contract]pub fn read(x:Amount)->u32 ensures{result==x.amount()}{x.amount()}
    "#;
    model(source);
    let e = diagnostic(&source.replace("#[view]", ""));
    assert!(e.contains("pure specification expression"), "{e}");
}

#[test]
fn result_error_borrows_and_owned_options_are_distinct() {
    let source = r#"
        #[derive(Copy, Clone)]struct Point(u32);
        impl Point {
            fn move_to(&mut self,n:u32){self.0=n;}
            fn value(&self)->u32{self.0}
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut failed:Result<u32,Point>=Err(Point(5));
            failed.as_mut().unwrap_err().move_to(9);
            let temp=Some(Point(3));
            let derived=temp.map(|x|x).unwrap().value();
            failed.unwrap_err().value()==9 && derived==3 && temp.unwrap().value()==3
        }
    "#;
    model(source);
}

#[test]
fn receiver_macros_can_use_array_repeat_syntax() {
    model(
        r#"
        struct Factor(u32);
        impl Factor {
            fn repeated(&self)->u32{
                let xs=alloc::vec![self.0;2];
                xs[0]+xs[1]
            }
        }
        #[contract]pub fn run()->u32 ensures{result==6}{Factor(3).repeated()}
    "#,
    );
}
