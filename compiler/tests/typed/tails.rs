use crate::{diagnostic, model, proof_error};

#[test]
fn a_front_or_back_cut_shortens_only_the_shared_reference() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let row=[1u32,2,3,4,5,6];
        let mut view=row.as_slice();
        let front=view.split_off(..=1).unwrap();
        let back=view.split_off(2..).unwrap();
        let one=*view.split_off_first().unwrap();
        let two=view.split_off_last().copied();
        view.is_empty() && front[0]==1 && front[1]==2 && back[0]==5 && back[1]==6 &&
          one==3 && two==Some(4u32) && row[3]==4
    }"#,
    );
    model(
        r#"#[contract]pub fn run(n:u32)->bool requires{n>3}ensures{result}{
        let data=[1u32,2,3];
        let mut v:&[u32]=&data;
        let mut calls=0u32;
        let missing=v.split_off(..{calls+=1;n as usize});
        missing.is_none()&&v.split_off(..=usize::MAX).is_none() &&
          v.split_off(n as usize..).is_none() && calls==1 && v.len()==3 && v[0]==1
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut t=&[1u8,2][..];
        let a=t.split_off(..0).unwrap();
        let b=t.split_off(0..).unwrap();
        let c=t.split_off(..0).unwrap();
        a.is_empty() && b[0]==1 && b[1]==2 && c.is_empty() && t.split_off_first().is_none() && t.split_off_last().is_none()
    }"#,
    );
}

#[test]
fn detached_mutable_slices_remain_disjoint_as_the_cursor_moves_again() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut data=[1u32,2,3,4,5,6,7];
        let mut v=&mut data[1..6];
        let left=v.split_off_mut(..2).unwrap();
        let right=v.split_off_mut(2..).unwrap();
        let first=v.split_off_first_mut().unwrap();
        let last=v.split_off_last_mut().unwrap();
        let bad=v.split_off_first_mut().is_none();
        right[0]+=1;
        left.reverse();
        *first=8;
        *last=9;
        let empty=v.is_empty(); bad && empty && data[0]==1 && data[1]==3 && data[2]==2 && data[3]==8 && data[4]==9 && data[5]==7 && data[6]==7
    }"#,
    );
    model(
        r#"#[contract]pub fn run(k:u32)->bool requires{k==2} ensures{result}{
        let mut data=[1u32,2,3,4,5];
        let mut v=data.as_mut_slice();
        if let Some(prefix)=v.split_off_mut(..k as usize){prefix.fill(0);}
        let x=v.split_off_last_mut().map(|n|{*n=9;*n});
        v.reverse();
        x==Some(9u32) && data[0]==0 && data[1]==0 && data[2]==4 && data[3]==3 && data[4]==9
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut row=[1u32,2,3,4];
        let mut r:&mut [u32]=&mut row;
        let fail=r.split_off_mut(..=usize::MAX).is_none();
        let mut front=r.split_off_mut(..=2).unwrap();
        *r.split_off_last_mut().unwrap()=7;
        let x=front.split_off_first_mut().expect("present");
        front[0]=5;
        *x=6;
        fail && row[0]==6 && row[1]==5 && row[2]==3 && row[3]==7
    }"#,
    );
}

#[test]
fn a_failed_split_has_no_effect_on_the_next_reference() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let mut buf=[1u32,2,3];
        let mut r=&mut buf[..];
        let a=r.split_off_mut(4..).is_none();
        let Some(first)=r.split_off_first_mut()else{return false;};
        let b=r.split_off_mut(..3).is_none();
        let y=r.split_off_last_mut().unwrap();
        *first=8;
        *y=9;
        r[0]=7;
        a && b && buf[0]==8 && buf[1]==7 && buf[2]==9
    }"#,
    );
    let e=proof_error("#[contract]pub fn run() reads{} {let a=[0u32;0];let mut r=&a[..];r.split_off_last().unwrap();}");
    assert!(e.contains("No successful"), "{e}");
}

#[test]
fn detaching_requires_a_mutable_binding_with_the_right_access() {
    for (expr, reason) in [
        ("let a=&row[..];let _=a.split_off(..1);", "mutable"),
        ("let mut a=&row[..];let _=a.split_off(..);", "use ..end"),
        ("let mut a=&row[..];let _=a.split_off(1..2);", "use ..end"),
        (
            "let mut a=&mut row[..];let _=a.split_off_mut(1).is_some();",
            "one-sided",
        ),
        ("let _=row.split_off(..1);", "slice binding"),
        (
            "let mut a=&row[..];let _=a.split_off_mut(..1).is_some();",
            "exclusive",
        ),
        (
            "let mut a=&mut row[..];let _=a.split_off_last().is_some();",
            "shared",
        ),
        (
            "let a=&mut row[..];let _=a.split_off_first_mut().is_some();",
            "let mut",
        ),
        (
            "let mut a=&row[..];let _=a.split_off::<_>(..1);",
            "inferred",
        ),
        (
            "let mut a=&row[..];let _=a.split_off_first(0);",
            "expects 0",
        ),
        (
            "let mut a=&mut row[..];let q=a.split_off_last_mut().unwrap();row[0]=7;*q=1;",
            "borrowed",
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut row=[2u32,5];{expr}}}"
        ));
        assert!(err.contains(reason), "{expr} {err}");
    }
}
