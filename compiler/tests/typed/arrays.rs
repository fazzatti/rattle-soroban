use crate::{diagnostic, model, proof_error};

#[test]
fn const_generic_array_and_nested_copy_keep_their_types() {
    model(
        r#"
        fn first<T:Copy,const N:usize>(a:&[T;N])->T {a[0]}
        fn pass<T:Copy>(a:T)->T {a}
        #[contract] pub fn run(x:u64)->u64 ensures {result==x} {
            let row:[u64;2]=[x,5];
            let matrix=pass([row;2]);
            first(&matrix[1])
        }
    "#,
    );
    model(
        r#"#[contract] pub fn run(n:u32)->u32 ensures {result==n} {
        let a=[n,1,2];
        let [first,_,mut end]=a;
        end=first;
        end
    }"#,
    );
}

#[test]
fn indexing_checks_the_place_after_the_right_hand_side() {
    model(
        r#"#[contract] pub fn run()->u32 ensures {result==33} {
        let mut a=[3u32,4];
        let mut i=0usize;
        a[{i+=1;i-1}] += { i=1; 5u32 };
        a[0] = 10u32;
        a[0]+a[1]+i as u32*7
    }"#,
    );
    model("#[contract]pub fn run(i:u32)->u32 traps_if {i>=3} {[1u32,2,3][i as usize]}");
    let err=proof_error("#[contract]pub fn run(i:u32)->u32 ensures {result==4} {let mut a=[1u32;2];a[i as usize]=4;a[0]}");
    assert!(err.contains("Verification failed"), "{err}");
}

#[test]
fn generated_arrays_and_repeats_evaluate_exactly_once() {
    model(
        r#"#[contract]pub fn run()->bool ensures {result} {
        let mut n=0u32;
        let a:[u32;0]=[{n+=1;n};0];
        let b:[u32;3]=[{n+=1;n};3];
        let c:[u32;3]=core::array::from_fn(|i| {n+=1;i as u32+n});
        let d=c.map(move |v| {n+=1;v+n});
        a.is_empty() && a.first().is_none() && a.last().is_none() &&
        b.iter().copied().sum::<u32>()==6 && n==5 &&
        c.as_slice().contains(&5u32) && c.as_ref().len()==3 &&
        d.into_iter().sum::<u32>()==36
    }"#,
    );
}

#[test]
fn literal_and_computed_bytes_can_be_read_back() {
    model(
        r#"#[contract]pub fn run(n:u32)->u32 ensures {result==(n as u8 as u32)} {
        let mut b:[u8;3]=[0;3];
        b[1]=n as u8;
        let v= b.get(1).copied().unwrap();
        let data:[u8;2]=[0u8,v];
        data.last().cloned().unwrap() as u32
    }"#,
    );
}

#[test]
fn array_mutations_do_not_change_earlier_copies() {
    model(
        r#"#[contract] pub struct C;
    #[contractimpl] impl C {
        pub fn run(x:u32)->bool ensures {result} {
            let mut a=[x,3,4];
            let b=a;
            a.swap(0,1);
            a.reverse();
            let c=a;
            a.fill(0u32);
            let d=a;
            a.copy_from_slice(&b);
            b[0]==x && c[1]==x && d[0]==0 && a[2]==4
        }
    }"#,
    );
}

#[test]
fn malformed_arrays_fail_in_the_frontend() {
    for (source, message) in [
        ("let a:[u32;3]=[1,2];", "expected Array"),
        ("let a=[];", "annotate an empty"),
        ("let a=[1u64;257];", "at most 256"),
        ("let a=[1u8;65537];", "65536 bytes"),
        ("let a=core::array::from_fn(|_| 0);", "annotate the array"),
        ("let [a,b]=0u32;", "expected an array"),
        ("let [a,a]=[1,2];", "duplicate binding"),
        ("let [a,..]=[1,2];", "expected an array binding"),
        ("let a=[1];a[0]=3;", "mutable local array"),
        ("let mut a=1u32;a[0]=2;", "use set"),
        ("let a=[1u32]; a.unknown();", "array operation"),
        ("let mut a=[1u32]; a.swap(0);", "array mutation"),
        (
            "let a=[1u32]; let v=Vec::from_array(&e,a[0]);",
            "or a fixed array",
        ),
        (
            "let a=[1u32];let v:Val=a.into_val(&e);",
            "fixed arrays are local",
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub struct A;#[contractimpl] impl A{{pub fn run(e:Env){{{source}}}}}"
        ));
        assert!(err.contains(message), "{source} {err}");
    }
    let err = diagnostic("#[contract]pub fn run(a:[u32;2])->u32 {a[0]}");
    assert!(err.contains("fixed arrays are local"), "{err}");
    let too_large = "1u32+".repeat(36);
    let err = diagnostic(&format!(
        "#[contract]pub fn run() {{let _=[2u32;256].map(|v|{too_large}v);}}"
    ));
    assert!(err.contains("array callback expands"), "{err}");
}

#[test]
fn array_lengths_accept_a_const_block_only_with_a_single_value() {
    model("#[contract]pub fn run(x:u32)->u32 ensures {result==x} {let a:[u32;{3}]=[x;{3}];a[2]}");
    assert!(
        diagnostic("#[contract]pub fn run(x:u32) {let a=[x;{1;3}];}")
            .contains("unsigned 32-bit literal")
    );
}

#[test]
fn shifts_and_generic_dimensions_have_independent_types() {
    model(
        r#"fn last<T:Copy>(a:[T;2])->T{a[1]}
        #[contract]pub fn run()->u64 ensures {result==12} {
            let mut a=[0u64,3];
            a[1]<<=2u32;
            last(a)
        }"#,
    );
    for declaration in ["fn outer<T>(x:[T;types::N]){}", "fn outer<T>(x:[T;M]){}"] {
        let msg = diagnostic(&format!(
            "{declaration} #[contract]pub fn run(){{outer([1u32,2]);}}"
        ));
        assert!(
            msg.contains("unsigned") || msg.contains("parameter") || msg.contains("generic"),
            "{msg}"
        );
    }
}

#[test]
fn shared_iterators_track_the_reference_depth_at_each_callback() {
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==22} {
        let a=[1u32,2,4];
        let mut n=0u32;
        for &v in &a {n+=v;}
        let r=&a;
        for v in r {n+=*v;}
        let m=a.iter().filter(|v:&&u32| **v>1)
            .map(|&v|v).sum::<u32>();
        let &x=(&2u32);
        n+m+x
    }"#,
    );
    for (expr, err) in [
        (
            "a.iter().map(|v:&mut u32| *v).sum::<u32>()",
            "closure parameter",
        ),
        ("a.into_iter().copied().sum::<u32>()", "iterator adapter"),
        ("a.iter().map(|v| **v).sum::<u32>()", "unsupported unary"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run()->u32 {{let a=[1u32];{expr}}}"
        ));
        assert!(msg.contains(err), "{msg}");
    }
}

#[test]
fn sdk_buffers_and_integer_encodings_expose_mutable_byte_arrays() {
    model(
        r#"#[contract] pub struct A;
        #[contractimpl] impl A{
            pub fn test()->u32 ensures {result==0x0302ff00} {
                let mut raw=0x03020100u32.to_le_bytes();
                raw[1]=255u8;
                u32::from_le_bytes(raw)
            }
            pub fn copy(e:Env, x:BytesN<2>)->BytesN<2> reads{} {
                let mut out=x.to_array();
                out.reverse();
                BytesN::from_array(&e,&out)
            }
        }
    "#,
    );
}

#[test]
fn element_reference_arrays_preserve_update_order_and_disjointness() {
    model(
        r#"#[contract] pub fn run()->u32 ensures {result==54} {
        let mut x=[1u32,2,3];
        let old=x.each_ref().map(|v:&u32|*v);
        let mut count=0u32;
        let adjusted=x.each_mut().map(|v:&mut u32|{count+=1;*v+=count;*v});
        let [a,_,b]=x.each_mut();
        core::mem::swap(a,b);
        *a+=1;
        let [left,right,_]=x.each_ref();
        *left+*right+old[0]+adjusted[0]+adjusted[1]+adjusted[2]+count*10
    }"#,
    );
    model(
        r#"#[contract] pub fn run()->u32 ensures {result==10} {
        let mut x=[1u32,2];
        x.as_mut_slice().reverse();
        let s=x.as_mut_slice();
        s[0]+=2;
        for n in x.each_mut() { *n*=2; }
        x.each_ref().into_iter().copied().sum::<u32>()
    }"#,
    );
    model(
        r#"#[contract] pub fn run()->bool ensures {result} {
        let mut x=[0u32;0];
        x.each_ref().is_empty() && x.each_mut().len()==0usize
    }"#,
    );
}

#[test]
fn borrowed_array_errors_are_diagnostic() {
    for (body, want) in [
        ("let [a,b]=x.each_mut(); x[1]=3; *a=*b;", "already mutably"),
        ("let [a,a]=x.each_ref();", "duplicate binding"),
        ("let [a]=x.each_ref();", "2 arguments"),
        ("let [a,1]=x.each_mut();", "names or _"),
        ("let [a,b]=x.each_ref() else {return;};", "fixed length"),
        ("let [a,b]=1u32.each_ref();", "fixed array"),
        ("1u32.each_ref().map(|x|*x);", "fixed array"),
        ("x.each_mut().unknown();", "consume array"),
        ("let r=x.as_slice().reverse();", "mutable array slice"),
        (
            "let mut a=Some(3u32);let b=a.as_mut_slice();",
            "as_mut_slice",
        ),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn wrong(){{let mut x=[1u32,2];{body}}}"
        ));
        assert!(msg.contains(want), "{body}: {msg}");
    }
    assert!(diagnostic(
        "#[contract] pub fn wrong(mut x:u32) ensures {[x].each_mut().is_empty()} {}"
    )
    .contains("mutable views"));
}

#[test]
fn immutable_input_cannot_be_turned_into_a_writable_heap_slice() {
    let err = diagnostic(
        r#"extern crate alloc;
        use alloc::vec::Vec;
        #[contract]pub fn check() {
            let data:Vec<u32>=Vec::new();
            data.as_mut_slice().fill(4);
        }"#,
    );
    assert!(err.contains("mut") || err.contains("writable"), "{err}");
}
