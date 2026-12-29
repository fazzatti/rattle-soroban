//! Borrowed helpers, local inference and captured Rust closures.
use crate::{contract, diagnostic, model, proof_error};
use rattle_soroban::compile_unverified;
mod deployment;
mod services;

#[test]
fn nested_helpers_write_back_before_return_and_residuals() {
    model(
        r#"
        fn next(n:&mut u32){*n=n.wrapping_add(1);}
        fn collect(n:&mut u32,x:Option<u32>,k:&u32)->Option<u32>{
            next(n);
            let v=x?;
            if v==0 {return Some(*n);}
            *n=*k;
            Some(v)
        }
        #[contract] pub fn trial(v:Option<u32>)->(u32,Option<u32>)
           ensures { result.0==if v.unwrap_or(0)==0{2}else{5} }
           ensures { result.1==if v==Some(0){Some(2)}else{v} }
        {
            let mut n=1u32;
            let out=collect(&mut n,v,&5u32);
            (n,out)
        }
    "#,
    );
    assert!(proof_error("fn inc(n:&mut u32){*n+=1;} #[contract]pub fn f()->u32 ensures{result==0}{let mut n=0u32;inc(&mut n);n}").contains("result"));
}

#[test]
fn each_argument_of_a_private_helper_is_evaluated_once() {
    model(
        r#"
        fn distribute(x:&mut u32,y:&mut u32,n:u32){
            *x=n;
            *y=n+2;
        }
        #[contract]pub fn run()->(u32,u32,u32)
          ensures{result.0==4&&result.1==6&&result.2==1}
        {
            let mut a=[0u32;2];
            let mut calls=0u32;
            let mut t=(1u32,false);
            distribute(&mut a[{calls+=1;0}],&mut t.0,4);
            (a[0],t.0,calls)
        }
    "#,
    );
}

#[test]
fn inlining_preserves_environment_and_digest_provenance() {
    model(
        r#"
    use soroban_sdk::crypto::Hash;
    #[contract] pub struct App;
    #[contractimpl] impl App {
        fn view(h:Hash<32>)->BytesN<32>{h.to_bytes()}
        fn seen(host:&Env,h:&Hash<32>,index:&mut Map<u32,BytesN<32>>){
            index.set(1,Self::view(h.clone()));
            let _=host.ledger().sequence();
        }
        pub fn add(e:Env,msg:Bytes)->BytesN<32>
            reads {} ensures{result.len()==32}
        {
            let mut index=Map::<u32,BytesN<32>>::new(&e);
            let hash=e.crypto().sha256(&msg);
            Self::seen(&e,&hash,&mut index);
            index.get(1).unwrap()
        }
    }"#,
    );
    for (s, diagnosis) in [
        (
            "fn g(x:&Hash<32>){} #[contract]pub fn f(x:BytesN<32>){g(&x);}",
            "expects a digest",
        ),
        (
            "fn g(x:&mut u32){} #[contract]pub fn f(mut x:i32){g(&mut x);}",
            "expected mutable",
        ),
        (
            "fn g(x:&mut u32,y:&mut u32){} #[contract]pub fn f(mut x:u32){g(&mut x,&mut x);}",
            "mutably borrowed",
        ),
        (
            "fn g(x:&mut u32){g(x);} #[contract]pub fn f(mut x:u32){g(&mut x);}",
            "recursive borrowed",
        ),
        (
            "fn g(x:&mut u32){*x=y;} #[contract]pub fn f(mut x:u32,y:u32){g(&mut x);}",
            "unknown",
        ),
        (
            "fn g(x:&mut u32) reads {} {} #[contract]pub fn f(){}",
            "public caller",
        ),
        (
            "fn g(x:&mut u32)->bool{true} #[contract]pub fn f(mut x:u32) ensures{g(&mut x)}{}",
            "specification",
        ),
        (
            "#[contract]pub fn f(x:&mut u32){}",
            "unsupported Soroban type",
        ),
        (
            "#[contract]pub fn f(x:Hash<32>){}",
            "invalid type parameters",
        ),
    ] {
        let msg = diagnostic(s);
        assert!(msg.contains(diagnosis), "{s}\n{msg}");
    }
    let calls = "bump(&mut x);".repeat(257);
    let msg = diagnostic(&format!(
        "fn bump(x:&mut u32){{*x+=1;}} #[contract]pub fn f(mut x:u32){{{calls}}}"
    ));
    assert!(msg.contains("256 borrowed"), "{msg}");
}

#[test]
fn a_named_closure_keeps_its_own_bindings_and_local_return_target() {
    model(
        r#"#[contract]pub fn run(x:u32)->(u32,u32,u32)
      ensures {result.0==x&&result.1==5&&result.2==6}
    {
        let mut total=3u32;
        let mut next=move |n:u32|->u32{ total+=1; if n==0{return total;} total+n };
        let first=next(1);
        let scale=|i:u32|x.wrapping_add(i);
        let x=42u32;
        let again=|n:u32|scale(n);
        let last=Some(0u32).map(&mut next).unwrap();
        (again(0),last,first+1)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==9}{
        let mut x=1u32;
        let update=|n:u32,x:&mut u32|*x+=n;
        update(2,&mut x);
        let r=&mut x;
        let mut more=||{*r+=1;};
        more();
        (|z:u32|z+5)(x)
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==8}{
        let n=|v:&u32|*v+1;
        let inc=|v|v+1;
        inc(n(&6u32))
    }"#,
    );
}

#[test]
fn closure_signature_and_capture_mistakes_do_not_become_implicit_copies() {
    for (body, expected) in [
        ("let result=||0;", "fresh name"),
        (
            "let mut x=0u32;let r=&mut x;let f=move||*r;",
            "move closure",
        ),
        (
            "let c=|x|x;let _=c(1u32);let _=Some(1i32).map(c);",
            "one inferred",
        ),
        (
            "let c=|x:&mut u32,y:u32|*x=y;let mut z=0u32;c(&mut z,1);",
            "mutable callback",
        ),
    ] {
        let s = format!("#[contract]pub fn f(){{{body}}}");
        let msg = diagnostic(&s);
        assert!(msg.contains(expected), "{s}\n{msg}");
    }
    let calls = "f(1u32);".repeat(257);
    let msg = diagnostic(&format!(
        "#[contract]pub fn run(){{let f=|v:u32|v;{calls}}}"
    ));
    assert!(msg.contains("256 named"), "{msg}");
}

#[test]
fn unsuffixed_literals_take_the_width_required_by_later_operations() {
    model(
        r#"#[contract] pub struct S; #[contractimpl]impl S{
        pub fn apply(flag:bool,x:i128)->(i128,u32)
            ensures{result.0==if flag{x}else{0}}
            ensures{result.1==7}
        {
            let n=if flag{1}else{0};
            let zero=0;
            let mut acc=0;
            acc+=7u32;
            let(_,v)=if flag{(0,x)}else{(x,0)};
            (v*n+zero,acc)
        }
    }"#,
    );
    model(
        r#"#[contract] pub struct S; #[contractimpl]impl S{
        pub fn total(x:u64)->u64
        requires { x<100 }
        ensures{result==x+11}
        {
            let a=match x{0=>2,_=>2};
            let b=(1+2);
            let c={let _=2;6};
            let _=-1;
            a+x+b+c
        }
    }"#,
    );
    let msg = diagnostic("#[contract] pub fn run(x:i64,y:u64){let n=1;let _=x+n;let _=n+y;}");
    assert!(msg.contains("expected"), "{msg}");
}

#[test]
fn const_sizes_turbofish_and_text_use_the_declaring_scope() {
    model(
        r#"
      use soroban_sdk::*;
      mod config {pub const WIDTH:usize=4;pub const LABEL:&str="rates";}
      use config::WIDTH as N;
      const NEG:isize=-1;
      type Tags=Vec<u32>;
      fn length<const N:usize>(b:BytesN<N>)->u32{b.len()}
      #[contract] pub struct S;
      #[contractimpl]impl S{
        pub fn collect(e:Env,k:BytesN<N>)->u32
            reads {} ensures{result==12}
        {
            let a=Tags::from_array(&e,[1u32,2]);
            let b=BytesN::<N>::from_array(&e,&[0;N]);
            let c=Vec::<u32>::from_slice(&e,&[3u32]);
            let name=Bytes::from_slice(&e,config::LABEL.as_bytes());
            assert!(NEG<0);
            assert!(length::<4>(&k)==b.len());
            a.len()+b.len()+c.len()+name.len()
        }
      }
    "#,
    );
    for (body, expected) in [
        ("let _=Vec::<u8>::new(&e);", "local Rust"),
        ("type X=u32;let _=X::new(&e);", "nested declarations"),
        ("let _=BytesN::<3>::from_array(&e,&[1,2]);", "BytesN"),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn f(e:Env){{{body}}}"));
        assert!(msg.contains(expected), "{msg}");
    }
    assert!(
        diagnostic("type Bad=u32; #[contract]pub fn f(e:Env){let _=Bad::new(&e);}")
            .contains("SDK collection")
    );
    compile_unverified(&contract(
        "#[contract]pub fn f(label:String)->Bytes{label.as_bytes()}",
    ))
    .unwrap();
}

#[test]
fn object_order_cannot_be_deduced_from_constant_interning_order() {
    model(
        r#"#[contract]pub fn symbols(a:Symbol,b:Symbol,c:Symbol)->Symbol
        ensures{ result==a || result==b }
        ensures{ result.le(&a) && result.le(&b) }
        ensures{ a>b || b>c || a<=c }
        { a.min(b) }"#,
    );
    model(
        r#"#[contract]pub fn ordered()->bool ensures{result} {
        let z=b"z";
        let a=b"a";
        z.gt(&a)&&a.lt(&z)&&z.ge(&a)&&z.ne(&a)&&z.max(a).eq(&z)
    }"#,
    );
    assert!(
        proof_error("#[contract]pub fn f(a:Bytes,b:Bytes)->bool ensures{result}{a<=b}")
            .contains("f")
    );
}

#[test]
fn closure_helpers_and_explicit_types_keep_the_expected_error_paths() {
    let s = r#"#[contract]pub fn app(mut x:u32)->u32 ensures{result==x.wrapping_add(1)} {
        let step=|n:&mut u32|*n=n.wrapping_add(1);
        step(&mut x);
        x
    }"#;
    model(s);
    model(
        r#"#[contract]pub fn scale(x:u32)->u32 ensures{result==x}{
        let mut n=3;
        n=x;
        n
    }"#,
    );
    model(
        r#"#[contract]pub fn inc(x:u32)->u32 ensures{result==x.wrapping_add(3)}{
        let f=|z:u32|z.wrapping_add(1);
        let g=|z:u32|f(z);
        g(f(g(x)))
    }"#,
    );
    assert!(
        diagnostic("fn inc(x:&mut u32){*x+=1;} #[contract]pub fn run(x:u32){inc(x);}")
            .contains("&mut")
    );
}

#[test]
fn mutating_a_value_parameter_is_distinct_from_writing_through_a_borrow() {
    model(
        r#"fn copy(x:&mut u32,mut n:u32){n+=1;*x=n;}
    #[contract]pub fn run(n:u32)->(u32,u32) ensures{result.0==n+1 && result.1==n}
    {let mut x=0u32;copy(&mut x,n);(x,n)}"#,
    );
    assert!(diagnostic("#[contract]struct C;impl C{fn f(&self,x:&mut u32){*x=0;}}#[contractimpl]impl C{pub fn g(){}}").contains("named contract argument"));
}

#[test]
fn sdk_calls_arg_types_and_invalid_branch_shapes_are_checked_before_lowering() {
    for body in [
        "let ledger=e.ledger(); ledger();",
        "let xs=Vec::<u32>::new(&e,&e);",
        "let _=if flag{(n,0)}else{(1,n,1)};",
        "let _=if flag{(n,n)}else{3};",
        "let _=if flag{(n,n)}else{(1,2,3)};",
        "let _=if flag{(n,n)}else{(true,n)};",
        "let _=if flag{(0,n)}else{(true,n)};",
    ] {
        let result = compile_unverified(&contract(&format!(
            "#[contract]pub fn check(e:Env,n:u32,flag:bool){{{body}}}"
        )));
        assert!(result.is_err(), "{body}");
    }
    model(
        r#"use num_integer::Roots;
        const WIDTH:usize=2+2;
        #[contract]pub fn root(x:u32)->u32 ensures{result==x.isqrt()}{x.sqrt()}
    "#,
    );
    let err = diagnostic("const W:usize=2u16;#[contract]pub fn f()->u32{W as u32}");
    assert!(err.contains("expected"), "{err}");
    let account = r#"
        #[contracterror]#[repr(u32)]pub enum Failure{Empty=1}
        #[contract]pub struct Gate;
        #[contractimpl]impl Gate{
            pub fn __constructor(n:u32)->Result<(),Failure>{
                if n==0{Err(Failure::Empty)}else{Ok(())}
            }
            pub fn open()->bool{true}
        }"#;
    compile_unverified(&contract(account)).unwrap();
    assert!(diagnostic(&account.replace("Result<(),", "Result<u32,")).contains("__constructor"));
}

#[test]
fn constants_are_evaluated_at_each_declared_width_before_optimization() {
    model(
        r#"
        const DAY:u32=17_280;
        const EXTEND:u32=7*DAY;
        const AT:u32=EXTEND-DAY;
        const FLAGS:u32=(1u32<<31) | ((15 & 7) ^ 2);
        const RESET:u32=(FLAGS << 1) >> 1;
        const REM:i32=(-17 % 4) + (-7 / 2);
        const SMALL:i8=255u32 as i8;
        #[contract]pub fn values()->(u32,u32,i32,i32)
            ensures{result.0==103680 && result.1==5 && result.2== -4 && result.3== -1}
        {(AT,RESET,REM,SMALL as i32)}"#,
    );
    for (decl, why) in [
        ("u32=u32::MAX+1", "overflow"),
        ("i32=i32::MIN / -1", "overflow"),
        ("i32=i32::MIN % -1", "overflow"),
        ("u128=u128::MAX*u128::MAX", "overflow"),
        ("u32=1 << 32", "overflow"),
        ("u32=9 / 0", "zero"),
        ("u32=2u32.pow(32)", "overflow"),
        ("u128=2u128.pow(256)", "overflow"),
        ("bool=1u32<3", "closed integer"),
        ("u32=2u32.checked_mul(6).unwrap()", "closed integer"),
    ] {
        let msg = diagnostic(&format!("const K:{decl};#[contract]pub fn f(){{let _=K;}}"));
        assert!(msg.contains(why), "{decl}: {msg}");
    }
}
