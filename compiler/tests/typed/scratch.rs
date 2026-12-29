use crate::{diagnostic, model, proof_error};

#[test]
fn scratch_exposes_only_an_initialized_view() {
    model(
        r#"use core::mem::MaybeUninit;
      #[contract]pub fn run(n:u32)->bool ensures{result}{
        let mut c=MaybeUninit::uninit();
        let result_ref=c.write(n);
        *result_ref^=1;
        let old=*result_ref;
        let next=*c.write(5);
        let mut q:MaybeUninit<u32>=MaybeUninit::zeroed();
        old==(n^1)&&next==5&&*q.write(7)==7
      }"#,
    );
    model(
        r#"use core::mem::MaybeUninit as Cell;
      #[contract]pub fn run()->bool ensures{result}{
        let mut calls=0u32;
        let mut c=Cell::new({calls+=1;calls});
        let mut empty=[Cell::new({calls+=1;calls});0];
        let x=empty.write_copy_of_slice(&[]).is_empty();
        *c.write({calls+=1;calls})==3 && calls==3 && x
      }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row:[core::mem::MaybeUninit<u8>;3]=[core::mem::MaybeUninit::uninit();3];
        let view:&mut [u8]=row.write_copy_of_slice(&[1,2,3]);
        view.reverse();
        view[0]=8;
        let old=view[0] as u32;
        let again=row.write_clone_of_slice(&[4;3]);
        old==8 && again.len()==3 && again[1]==4
      }"#,
    );
    model(
        r#"use core::mem;
      #[contract]pub fn run(n:u32)->bool traps_if{n!=3} ensures{result}{
        let data=[2u32,4,8,16];
        let mut buf=[mem::MaybeUninit::uninit();3];
        let view=buf.write_copy_of_slice(&data[..n as usize]);
        view[0]=4;
        view[0]==4 && view[2]==8 && data[0]==2
      }"#,
    );
    assert!(proof_error(
        r#"use core::mem::MaybeUninit;
        #[contract]pub fn run()->bool ensures{result}{
          let mut row=[MaybeUninit::<u32>::uninit();2];
          row.write_clone_of_slice(&[1u32,2])[0]==2
        }"#
    )
    .contains("run"));
}

#[test]
fn pointer_observations_only_use_the_offset_within_the_allocation() {
    model(
        r#"use core::mem::MaybeUninit;
      #[contract]pub fn run(n:u32)->bool ensures{result}{
        let mut x=MaybeUninit::new(n);
        let p=x.as_ptr();
        let q=x.as_mut_ptr();
        let mut row=[1u32,2,3];
        let r=row.as_ptr_range();
        let m=row.as_mut_ptr_range();
        let base=row.as_ptr();
        let other=row.as_mut_ptr();
        !q.is_null()&&p==q.cast_const()&&base==r.start&&base==other.cast_const()
        &&r.start<r.end&&m.end.cast_const()==r.end&&r.contains(&base)&&!r.contains(&r.end)
        &&!m.is_empty()&&row[..0].as_ptr_range().is_empty()
      }"#,
    );
    model(
        r#"#[contract]pub fn run(i:u32)->bool ensures{result}{
        let row=[2u32,3,5];
        let p=row.as_ptr().wrapping_add(i as usize);
        let r=row[1..].as_ptr_range();
        let offset=i&0x3fffffff;
        r.contains(&p)==(offset==1||offset==2) && p.wrapping_sub(i as usize)==row.as_ptr()
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool requires{n<=3} ensures{result}{
        let data=[11u32,11,11,11];
        let mut i=n;
        let item=&data[{i+=1;(i-1)as usize}];
        let window=&data[1..3];
        let offset=window.element_offset(item);
        let full:&[u32]=data.as_slice();
        let duplicate=data;
        full.element_offset(&data[2])==Some(2usize)&&data.element_offset(item)==Some(n as usize)
        &&i==n+1&&duplicate.element_offset(item).is_none()
        &&offset==(if n==1 || n==2 {Some((n-1)as usize)}else{None})
    }"#,
    );
    model(
        r#"#[contract]pub fn run(i:u32)->u32 traps_if{i>=3}ensures{result==i}{
        let row=[12u32,12,12];
        row.element_offset(&row[i as usize]).unwrap() as u32
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row=[5u32,2,4];
        let base=row.as_ptr();
        let tail=&mut row[1..];
        let m=tail.as_mut_ptr_range();
        tail.swap(0,1);
        m.start.cast_const()==base.wrapping_add(1) && row[2]==2
    }"#,
    );
}

#[test]
fn no_raw_reads_unrelated_comparisons_or_overlapping_scratch_writes() {
    for (body, why) in [
        (
            "let p=MaybeUninit::<u32>::uninit();let _=p.write(1);",
            "mutable scratch",
        ),
        ("let mut p=MaybeUninit::new(());", "needs storage"),
        (
            "let mut p=MaybeUninit::new(1u32);let x=p.write(3);let y=p.write(7);*x=*y;",
            "borrowed",
        ),
        (
            "let mut p=MaybeUninit::new(1u32);let q=p;",
            "fresh MaybeUninit",
        ),
        (
            "let p=MaybeUninit::<u32>::uninit();let _=p.assume_init();",
            "p",
        ),
        (
            "let mut p=[MaybeUninit::<u32>::uninit();2];let a=[1i32,2];let _=p.write_copy_of_slice(&a);",
            "types must match",
        ),
        (
            "let mut p=[MaybeUninit::<u32>::uninit();2];let _=p.write(1);",
            "write for one",
        ),
        (
            "let a=[0u32];let b=a;let _=a.as_ptr()==b.as_ptr();",
            "same allocation",
        ),
        ("let a=[0u32];let p=a.as_ptr();let _=p as usize;", "p"),
        (
            "let a=[0u32];let p=a.as_ptr();let _=*p;",
            "unsupported unary",
        ),
        (
            "let a=[0u32];let _=a.as_ptr().wrapping_add(1).is_null();",
            "absolute address",
        ),
        ("let a=[0u32];let _=a.as_mut_ptr_range();", "mutable local"),
        (
            "let a=[0u32];let _=a.as_ptr().wrapping_add(1) < a.as_ptr();",
            "absolute address",
        ),
        ("let a=[0u32];let _=a.element_offset(&[2i32][0]);", "name"),
    ] {
        let error = diagnostic(&format!(
            "use core::mem::MaybeUninit;#[contract]pub fn run(){{{body}}}"
        ));
        assert!(error.contains(why), "{body} => {error}");
    }
}

#[test]
fn positions_work_for_arrays_and_live_views_and_reject_foreign_origins() {
    model(
        r#"use core::mem::MaybeUninit;
    #[contract]pub fn run()->bool ensures{result}{
        let mut row=[true,false];
        let start:*const bool=(&row).as_ptr();
        let a=row.as_slice().as_ptr();
        let b=row.as_mut_slice().as_mut_ptr();
        let slots=[MaybeUninit::<u32>::uninit();2];
        let mut matrix=[[3u16,4],[7u16,8]];
        let r=matrix.as_ptr_range();
        let live=&mut matrix;
        let p=live.as_ptr();
        let n=7u32;
        let ref_n=&n;
        !slots.as_ptr().is_null() && a==b.cast_const() && a==start &&
        p==r.start && p.wrapping_add(2)==r.end && *ref_n==7
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut data=[9u32,7,4];
        let p=data.as_ptr();
        let value=&mut data[2];
        let a=[3u32];
        *value+=1;
        let mut dest=[1u32;4];
        let r=dest.as_ptr_range();
        let head=&mut dest[..2];
        let from=head.as_ptr();
        r.contains(&from) && from==r.start && data[2]==5 &&
        !p.is_null() && a.as_ptr_range().contains(&a.as_ptr())
    }"#,
    );
    for (stmt, reason) in [
        ("let a=[1u32];let t:&[u32]=&a[0];", "expected an array"),
        ("let a=[1u32];let t:&[u16]=&a[..];", "slice element type"),
        (
            "let arr=[1u32];let x:&[u8]=arr.as_slice().split_at(0).1;",
            "slice element type",
        ),
        ("let a=[1u32];let p=(&a).as_mut_ptr();", "exclusive"),
        ("let a=[1u32];let p=a[0].as_ptr();", "name"),
        (
            "let x=MaybeUninit::new(2u32);let p=x.as_mut_ptr();",
            "let mut",
        ),
        (
            "let x=MaybeUninit::uninit();let p=x.as_ptr();",
            "specify the type",
        ),
        (
            "let x=MaybeUninit::<(u32,u32)>::uninit();let p=x.as_ptr();",
            "primitive element",
        ),
        (
            "let a=[1u32];let b=2i32;let _=a.element_offset(&b);",
            "same element type",
        ),
        (
            "let a=[1u32];let b=[1u32];let _=a.as_ptr_range().contains(&b.as_ptr());",
            "same allocation",
        ),
        (
            "let a=[1u32];let p=a.as_ptr_range().wrapping_add(1);",
            "select start",
        ),
        ("let a=[1u32];let mut p=a.as_ptr();", "immutable name"),
        ("let a=[1u32];let _=a.as_ptr();", "bind a relative pointer"),
        (
            "let a=[1u32];let p=a.as_ptr();let q=p.start;",
            "start and end",
        ),
        ("let a=[1u32];let p:*const i32=a.as_ptr();", "pointee"),
        ("let a=[1u32];let p:*mut u32=a.as_ptr();", "mutable pointer"),
        ("let a=[1u32];let p:*const u32=a.as_ptr_range();", "pointee"),
        (
            "let a=[1u32];let p=a.as_ptr();let q=p.wrapping_sub();",
            "expects 1",
        ),
        ("let a=[1u32];let x:&mut [u32]=&[1,2];", "shared reference"),
        (
            "let x=Some(2u32);let y=x.unwrap();let t:&[u8]=&[y];",
            "expected",
        ),
    ] {
        let msg = diagnostic(&format!(
            "use core::mem::MaybeUninit;#[contract]pub fn run(){{{stmt}}}"
        ));
        assert!(msg.contains(reason), "{stmt}: {msg}");
    }
    let err = diagnostic(
        "extern crate alloc;use alloc::vec;#[contract]pub fn run(){let mut a=vec![1u32];let p=a.as_ptr();a.push(2);let _=p==a.as_ptr();}",
    );
    assert!(err.contains("can move"), "{err}");
}

#[test]
fn scratch_type_annotations_and_writes_are_checked_before_binding() {
    for (stmt,reason) in [
        ("let a=MaybeUninit::<3>::uninit();","element type"),
        ("let a=MaybeUninit::<u32,u8>::uninit();","one element"),
        ("let a=MaybeUninit::<u32>::uninit_array();","use MaybeUninit"),
        ("let a:[MaybeUninit<u32>;2]=[MaybeUninit::uninit();3];","array length"),
        ("let a:&u32=MaybeUninit::uninit();","annotation"),
        ("let a:MaybeUninit<u32>=MaybeUninit::<u8>::zeroed();","conflicting"),
        ("let _=MaybeUninit::<u8>::zeroed();","to a name"),
        ("let ref a=MaybeUninit::<u8>::zeroed();","directly"),
        ("let mut x=MaybeUninit::zeroed();x.write(());","needs storage"),
        ("let mut x=MaybeUninit::<_>::zeroed();let value=x.write(1);x.write(2);let other=*value;","borrowed"),
        ("let u=(3u32)();","expected a name"),

    ]{
        let msg=diagnostic(&format!("use core::mem::MaybeUninit;#[contract]pub fn run(){{{stmt}}}"));
        assert!(msg.contains(reason),"{stmt}: {msg}");
    }
    model(
        r#"use core::mem::MaybeUninit;#[contract]pub fn run()->u32 ensures{result==7}{
        let mut x:MaybeUninit<u32>=MaybeUninit::<u32>::uninit();
        *x.write(7)
    }"#,
    );
}

#[test]
fn a_borrowed_element_keeps_its_exact_origin_through_local_aliases() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row=[8u32,8,8];
        let window=&mut row[..2];
        let child=&mut window[1];
        *child=5;
        row[1]==5
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let data=['a','é','雪'];
        let mut p=[5u16,6,7];
        let mut window:&mut [u16]=&mut p;
        let r=window.as_ptr_range();
        let pos=window.as_mut_ptr();
        let d=data.as_ptr_range();
        r.contains(&pos.cast_const()) && d.end==d.start.wrapping_add(3)
    }"#,
    );
    let msg = diagnostic("#[contract]pub fn run(){let x=[0u32];let p:u64=x.as_ptr();}");
    assert!(msg.contains("raw pointer type"), "{msg}");
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let x=[1u32;2];let mut a=0u32;let r=&mut a;
        x.element_offset(r).is_none()
    }"#,
    );
}

#[test]
fn a_user_defined_constructor_wins_over_the_scratch_alias() {
    model(
        r#"struct MaybeUninit(u32);
       #[contract]pub fn run(x:u32)->u32 ensures{result==x}{
           let item=MaybeUninit(x);
           item.0
       }"#,
    );
}
