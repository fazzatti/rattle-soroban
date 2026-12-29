//! Exclusive local updates and optional storage in Wasm locals.
use crate::{diagnostic, model, proof_error};

#[test]
fn taking_and_replacing_return_the_previous_value() {
    model(
        r#"#[contract] pub fn edit(mut x:Option<u32>,n:u32)->(Option<u32>,Option<u32>,bool)
    ensures { result.0==x }
    ensures { result.1==Some(n) }
    ensures { result.2 }
    {
        let old=x.replace(n);
        let saved=x.take();
        (old,saved,x.is_none())
    }"#,
    );
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==43} {
        let mut x:Option<u32>=None;
        let r=x.insert(3);
        *r+=4;
        let saved=x.replace(36).unwrap();
        saved+x.take().unwrap()
    }"#,
    );
}

#[test]
fn optional_updates_are_visible_on_both_decisions_and_before_return() {
    model(
        r#"#[contract] pub fn decide(start:Option<u32>,take:bool)->(Option<u32>,Option<u32>,u32)
    ensures { result.2==if start.is_some() {1u32}else{0u32} }
    ensures { result.0.is_some()==(start.is_some()&&take) }
    ensures { result.1.is_some()==(start.is_some()&&!take) }
    ensures { start.is_none() || (if take { result.0 } else { result.1 }).unwrap()==start.unwrap()/2 }
    {
        let mut n=start;
        let mut calls=0u32;
        let saved=n.take_if(|v:&mut u32| {
            calls+=1;
            *v/=2;
            if take { return true; }
            false
        });
        (saved,n,calls)
    }"#,
    );
    assert!(proof_error(
        r#"#[contract] pub fn bad()->u32 ensures {result==2} {
        let mut n=Some(2u32);
        n.take_if(|x| {*x+=1; false});
        n.unwrap()
    }"#
    )
    .contains("bad"));
}

#[test]
fn eager_and_lazy_insertions_and_aliasing_of_a_selected_item() {
    model(
        r#"#[contract] pub fn edit()->(u32,u32) ensures { result.0==14 && result.1==3 } {
        let mut n=Some(2u32);
        let mut calls=0u32;
        *n.get_or_insert({calls+=1; 55})+=4;
        *n.get_or_insert_with(|| {calls+=100; 50})+=1;
        let old=n.take().unwrap();
        *n.get_or_insert_with(|| {calls+=2; old})+=2;
        *n.get_or_insert_default()+=1;
        let r:&mut u32=n.as_mut().expect("present");
        *r+=4;
        (n.unwrap(),calls)
    }"#,
    );
    model(
        r#"#[contract] pub fn f()->u32 ensures {result==15} {
        let mut n:Option<u32>=Default::default();
        let x=n.get_or_insert_default();
        let y=&mut *x;
        *y=12;
        *x+=3;
        n.unwrap()
    }"#,
    );
    model(
        r#"#[contracterror] enum Fault { A=1, B=2 }
    #[contract] pub fn f()->bool ensures {result} {
        let mut err:Result<u32,Fault>=Err(Fault::A);
        *err.as_mut().unwrap_err()=Fault::B;
        let mut ok:Result<u32,Fault>=Ok(2);
        *ok.as_mut().unwrap()+=1;
        err.unwrap_err()==Fault::B && ok.unwrap()==3
    }"#,
    );
}

#[test]
fn local_lifetime_and_write_order_in_ordinary_rust_places() {
    model(
        r#"#[contract] pub fn edit()->u32 ensures { result==27 } {
        let mut arr=[4u32,9];
        let mut i=0u32;
        let p=&mut arr[{ i+=1;i }];
        *p+=2;
        *p+=1;
        let mut a=(3u32,5u32);
        let v=&mut a.0;
        *v*=2;
        let a_ref=&mut a;
        a_ref.1+=3;
        i+arr[1]+a.0+a.1
    }"#,
    );
    model(
        r#"#[contract] pub fn edit()->u32 ensures { result==88 } {
        let mut a=4u32;
        let mut b=8u32;
        let x=&mut a;
        core::mem::swap(x,&mut b);
        let n=core::mem::replace(x,76);
        let m=core::mem::take(&mut b);
        a+n+m+b
    }"#,
    );
    model(
        r#"#[contract] pub fn edit(x:i32)->i32 ensures {result==x.min(4).max(0)} {
        core::cmp::max(core::cmp::min(x,4),0)
    }"#,
    );
}

#[test]
fn conflicts_and_mutability_errors_are_reported_before_emission() {
    for (body, error) in [
        ("let a=Some(1u32); a.take();", "mutable"),
        ("let a=1u32; let r=&mut a;", "mutable"),
        (
            "let mut a=3u32; let b=&mut a; a=0; *b+=1;",
            "already mutably borrowed",
        ),
        (
            "let mut a=3u32; let b=&mut a; let _=a; *b+=1;",
            "already mutably borrowed",
        ),
        (
            "let mut a=3u32; let b=&mut a; let c=&mut a; *b+=*c;",
            "already mutably borrowed",
        ),
        ("let mut a=3u32; let b=&mut a; b=0;", "write through"),
        ("let mut a=3u32; let b=&mut *a;", "cannot reborrow"),
        ("let mut a=3u32; *a=2;", "mutable reference"),
        ("let mut a=3u32; let b=&mut a[0];", "array"),
        ("let r=&mut missing;", "unknown local"),
        ("let mut a=2u32; let b:&mut i32=&mut a;", "annotate"),
        (
            "let mut a=2u32; let b=a.as_mut().unwrap();",
            "Option or Result",
        ),
        ("let mut a=Some(1u32); a.take(1);", "invalid arguments"),
        (
            "let mut a=Some(1u32); a.take_if(predicate);",
            "use a closure",
        ),
        (
            "let mut a=Some(1u32); a.take_if(|x:&u32| *x==0);",
            "callback input",
        ),
        (
            "let mut a=Some(1u32); a.take_if(|_| { a=None; true });",
            "already mutably borrowed",
        ),
        (
            "let mut a=Some(1u32); a.get_or_insert_with(|| a.unwrap());",
            "already mutably borrowed",
        ),
        (
            "let mut a=Some(1u32); let b=&mut a; let _=true.then(move || *b);",
            "cannot capture",
        ),
        (
            "let mut a=3u32; core::mem::swap(&mut a,&mut a);",
            "distinct",
        ),
        (
            "let mut a=3u32; let mut b=false; core::mem::swap(&mut a,&mut b);",
            "same type",
        ),
        ("let mut a=3u32; core::mem::take(a);", "&mut local"),
        ("let mut a=3u32; core::mem::drop(a);", "unsupported mem"),
        ("let n=Default::default();", "provide the target"),
        ("let mut x=2u32; -x=5;", "invalid assignment target"),
    ] {
        let msg = diagnostic(&format!("#[contract] pub fn wrong(){{ {body} }}"));
        assert!(msg.contains(error), "{body}: {msg}");
    }
    assert!(diagnostic(
        "#[contract] pub fn wrong(mut x:u32) ensures {core::mem::take(&mut x)==1}{}"
    )
    .contains("memory updates"));
}

#[test]
fn shared_mutable_and_pinned_callbacks_select_the_real_owner() {
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==27} {
       let mut x=Some(4u32);
       let a=x.as_ref().map(|v:&u32| *v).unwrap();
       let b=x.as_mut().map(|v:&mut u32| {*v+=2; *v}).unwrap();
       let c=*x.as_ref().as_deref().unwrap();
       *x.as_mut().as_deref_mut().unwrap()+=2;
       let pinned=core::pin::Pin::new(&mut x).as_pin_mut().unwrap();
       *pinned+=3;
       let d=*core::pin::Pin::new(&x).as_pin_ref().unwrap();
       a+b+c+d
    }"#,
    );
    model(
        r#"#[contracterror] enum Stop{ Invalid=4, Unauthorized=11 }
    #[contract] pub fn edit()->bool ensures {result} {
        let mut x:Result<u32,Stop>=Err(Stop::Invalid);
        let changed=x.as_mut().is_err_and(|error| {
            *error=Stop::Unauthorized;
            true
        });
        x.unwrap_err()==Stop::Unauthorized && changed
    }"#,
    );
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==7} {
        let mut x:Result<u32,bool>=Ok(5);
        *x.as_mut().as_deref_mut().unwrap()+=2;
        *x.as_ref().as_deref().unwrap()
    }"#,
    );
}

#[test]
fn optional_slices_have_zero_or_one_value() {
    model(
        r#"#[contract] pub fn inspect(x:Option<u32>)->bool ensures {result} {
        let mut y=x;
        y.as_mut_slice().iter_mut().for_each(|v| *v=9);
        x.as_slice().len()==if x.is_some(){1u32}else{0u32} &&
        x.as_slice().first().copied()==x && x.as_slice().last().copied()==x &&
        x.as_slice().is_empty()==x.is_none() &&
        y.as_mut_slice().get(1).is_none() && y.as_slice().get(0).copied()==y &&
        (x.is_none() || y==Some(9))
    }"#,
    );
}

#[test]
fn mutable_traversals_write_before_a_break_or_a_short_circuit() {
    model(
        r#"#[contract] pub fn mutate()->u32 ensures { result==122 } {
        let mut xs=[1u32,2,3];
        for x in &mut xs {
            *x+=1;
            if *x==3 {break;}
        }
        let stopped=xs.iter_mut().any(|v|{*v+=5; *v==7});
        if stopped {xs[0]*16+xs[1]+xs[2]+4} else {0}
    }"#,
    );
    model(
        r#"#[contract] pub fn mutate()->u32 ensures {result==14} {
        let mut xs=[1u32,2];
        let s=xs.iter_mut().map(|x|{*x+=2;*x}).sum::<u32>();
        let total=xs.iter_mut().fold(0u32,|n:u32,v:&mut u32| n+*v);
        total+s
    }"#,
    );
    model(
        r#"#[contract] pub fn mutate()->u32 ensures {result==20} {
        let mut x=Some(2u32);
        x.iter_mut().for_each(|v| *v+=3);
        let mut y:Result<u32,bool>=Ok(3);
        for v in y.iter_mut() { *v*=5; }
        x.unwrap()+y.unwrap()
    }"#,
    );
    model(
        r#"#[contract] pub fn mutate()->(u32,u32,u32,u32,u32) ensures {result.0==3} ensures {result.1==5} ensures {result.2==2} ensures {result.3==3} ensures {result.4==5} {
        let mut xs=[1u32,2,3];
        let y=xs.iter_mut().filter_map(|x|{*x+=1; (*x==3).then_some(*x)}).next();
        let z=xs.iter_mut().rev().find_map(|x|{*x+=2;Some(*x)});
        (y.unwrap(),z.unwrap(),xs[0],xs[1],xs[2])
    }"#,
    );
    model(
        r#"#[contract] pub fn mutate()->u32 ensures {result==9} {
        let mut x=[1u32,2];
        let v:Result<u32,bool>=x.iter_mut().try_fold(0u32, |sum,v|{*v+=1; Ok(*v+sum)});
        x[0]+x[1]+v.unwrap()-1
    }"#,
    );
}

#[test]
fn only_safe_transient_views_are_accepted() {
    for (body, want) in [
        ("let _=x.as_deref().unwrap();", "as_deref"),
        ("let _=x.as_pin_mut().unwrap();", "Pin::new"),
        (
            "let _=core::pin::Pin::new(&x).as_pin_mut().unwrap();",
            "matching reference",
        ),
        ("let _=x.as_slice().missing();", "option slice"),
        ("let _=x.as_slice().iter_mut().count();", "shared slice"),
        ("let _=x.iter_mut().last();", "consume mutable iterator"),
        ("let _=x.iter_mut().copied().count();", "owned value"),
        (
            "let mut y=3u32; let _=y.iter_mut().count();",
            "array, Option or Result",
        ),
        ("let mut y=3u32; y.as_mut().map(|x|*x);", "Option or Result"),
        ("let y=Some(3u32); y.as_mut().map(|x|*x);", "mutable local"),
        ("let y=Some(3u32); y.as_mut_slice().len();", "mutable local"),
    ] {
        let error = diagnostic(&format!(
            "#[contract] pub fn wrong(){{let mut x=Some(1u32); {body}}}"
        ));
        assert!(error.contains(want), "{body}: {error}");
    }
    assert!(diagnostic(
        "#[contract] pub fn f(mut x:Option<u32>) ensures {x.as_mut().is_some()} {}"
    )
    .contains("mutable views"));
}

#[test]
fn optional_patterns_write_to_the_selected_container_only() {
    model(
        r#"#[contract] pub fn grow(mut x:Option<u32>)->Option<u32>
        ensures {result==if x.is_some(){Some(if x.unwrap()>4294967293u32 {u32::MAX}else{x.unwrap()+2})}else{None}}
    {
        if let Some(value)=x.as_mut(){*value=value.saturating_add(1);}
        if let Some(ref mut value)=x { *value=value.saturating_add(1); }
        x
    }"#,
    );
    model(
        r#"#[contract] pub fn edit(a:bool)->u32 ensures {result==if a{5u32}else{16u32}}{
        let mut v:Result<u32,u32>=if a{Ok(4)}else{Err(8)};
        match &mut v {
            Ok(n) if *n<4 => *n=0,
            Ok(n)=>*n+=1,
            Err(error)=>*error*=2,
        }
        match &v { Result::Ok(x)=>*x,Result::Err(x)=>*x }
    }"#,
    );
    model(
        r#"#[contract] pub fn edit(mut x:Option<u32>)->u32
    ensures {result==if x.is_some(){17u32}else{0u32}} {
       let Some(v)=x.as_mut() else {return 0;};
       *v=17;
       x.unwrap()
    }"#,
    );
    model(
        r#"#[contract] pub fn read(x:Option<u32>)->u32 ensures {result==x.unwrap_or(0)} {
        let y=if let Some(&n)=x.as_ref(){n}else{0};
        if let Some(ref v)=x { *v } else { y }
    }"#,
    );
    model(
        r#"#[contract] pub fn capped()->u32 ensures {result==4} {
        let mut a=Some(2u32);
        #[bounded(2)]
        while let Some(v)=a.as_mut() && *v<4 {*v+=1;}
        a.unwrap()
    }"#,
    );
}

#[test]
fn patterns_keep_mutable_aliases_out_of_guards_and_incompatible_arms() {
    for (statement, message) in [
        (
            "if let Some(v)=x.as_mut(){x=None; *v=1;}",
            "already mutably",
        ),
        ("if let Some(v)=x.as_ref(){*v=1;}", "mutable local"),
        ("if let Some(ref mut v)=&mut x{ *v=1; }", "omit ref"),
        (
            "if let Some(v @ 0..=2)=x.as_mut(){ *v=1; }",
            "single binding",
        ),
        (
            "match x.as_mut(){Some(v) if {*v=0;true}=>{},_=>{}}",
            "mutable local",
        ),
        (
            "let mut r:Result<u32,u32>=Ok(3);match r.as_mut(){Ok(n)|Err(n)=>*n=4}",
            "separate arms",
        ),
        (
            "let mut r=Some((1u32,2u32));if let Some((a,b))=&mut r{}",
            "destructuring",
        ),
        ("let mut r=1u32; if let 2=&mut r{}", "Option or Result"),
        ("if let Some(&v)=x {}", "shared scrutinee"),
    ] {
        let err = diagnostic(&format!(
            "#[contract] pub fn wrong(mut x:Option<u32>){{{statement}}}"
        ));
        assert!(err.contains(message), "{statement}: {err}");
    }
}

#[test]
fn reborrowing_an_alias_keeps_every_ancestor_live() {
    let message = diagnostic(
        "#[contract] pub fn wrong(){let mut a=1u32;let p=&mut a;let q=&mut *p; a=9;*q=4;}",
    );
    assert!(message.contains("already mutably borrowed"), "{message}");
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==20} {
        let mut a:(u32,u32)=(1,2);
        let p=&mut (a);
        let q=&mut *p;
        (*q).0+=5;
        let v=&mut a.1;
        *v <<= 2;
        let n=true.then(move || 6u32);
        a.0+a.1+n.unwrap()
    }"#,
    );
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==5} {
        let mut a=Some(0u32);
        let p=&mut a;
        {let q=&mut *p; let _=q.replace(5);}
        a.unwrap()
    }"#,
    );
}

#[test]
fn invalid_projections_cannot_manufacture_a_reference() {
    for (body, message) in [
        (
            "let mut x=Some(1u32);let _=x.as_ref().as_deref_mut().unwrap();",
            "as_deref",
        ),
        (
            "let x=Some(1u32);let _=core::pin::Pin::new(x).as_pin_ref().unwrap();",
            "matching reference",
        ),
        (
            "let x=Some(1u32);let _=wrong(&x).as_pin_ref().unwrap();",
            "Pin::new",
        ),
        ("let mut x=3u32; core::mem::take(&x);", "&mut local"),
        ("let x=missing.insert(1);", "missing"),
        (
            "let x=Some(3u32);if let Some(a,b)=x.as_ref() {}",
            "arguments",
        ),
        (
            "let x=Some(3u32);if let Missing(v)=x.as_ref() {}",
            "does not match",
        ),
        ("let n=4u32;if let &x=n {}", "expected a variant"),
    ] {
        let msg = diagnostic(&format!("#[contract] pub fn wrong(){{{body}}}"));
        assert!(msg.contains(message), "{body}: {msg}");
    }
    for pattern in [
        "if let Some(ref mut p)=x {true}else{false}",
        "if let Some(v)=&mut x{true}else{false}",
    ] {
        let msg = diagnostic(&format!(
            "#[contract] pub fn wrong(mut x:Option<u32>) ensures {{{pattern}}} {{}}"
        ));
        assert!(msg.contains("mutable views"), "{pattern}: {msg}");
    }
}

#[test]
fn shared_scrutinees_and_nested_none_patterns_are_values() {
    model(
        r#"#[contract] pub fn edit()->u32 ensures {result==9} {
        let n=4u32;
        let v=match &n {4=>9,_=>0};
        let x:Option<Option<u32>>=Some::<_>(None);
        match x.as_ref() {Some(None)=>v,_=>0}
    }"#,
    );
}

#[test]
fn a_shadowing_let_else_can_observe_the_old_reference_in_its_fallback() {
    model(
        r#"#[contract] pub fn choose(x:Option<u32>)->u32
        ensures {result==x.unwrap_or(11)}
    {
        let mut original=10u32;
        let r=&mut original;
        *r+=1;
        let Some(r)=x else { return *r; };
        r
    }"#,
    );
}
