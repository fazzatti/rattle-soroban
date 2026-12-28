//! Only allocation-independent pointer observations can cross lowering.
use crate::{diagnostic, model, proof_error};

#[test]
fn relative_pointers_share_vector_slice_and_borrow_origins() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec![10u32,20,30];
            let a=v.as_ptr();
            let b=v.as_mut_ptr();
            let r=v.as_ptr_range();
            let s=&v[1..];
            let shared=&v;
            let same=shared.as_ptr()==a && s.as_ptr()==b.wrapping_add(1).cast_const();
            let alias=&mut v;
            let c=alias.as_mut_ptr();
            alias[1]+=7;
            same && !a.is_null() && !b.is_null() && b==c && a==c.cast_const() &&
                r.contains(&a.wrapping_add(2)) && !r.contains(&a.wrapping_add(3)) &&
                v.element_offset(&v[1])==Some(1usize) && v[1]==27
        }
    "#,
    );
}

#[test]
fn non_reallocating_updates_preserve_raw_identity_and_capture_old_endpoints() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec![2u8,3,4,5];
            let p=v.as_ptr();
            let old=v.as_ptr_range();
            let tail=v.split_off(2);
            let after=v.as_ptr()==p && old.end==p.wrapping_add(4);
            v.clear();
            let empty=v.as_ptr_range();
            after && v.as_ptr()==p && empty.is_empty() && tail[0]==4 && tail[1]==5
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec::Vec::<u8>::new();
            let old=v.as_ptr();
            v.push(1);
            let fresh=v.as_ptr();
            !old.is_null() && !fresh.is_null() && fresh==v.as_ptr()
        }
    "#,
    );
}

#[test]
fn raw_parts_have_exact_length_logical_capacity_and_a_symbolic_mutable_base() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut buf=alloc::vec::Vec::<u32>::with_capacity(8);
            buf.push(21);
            buf.push(34);
            let start=buf.as_mut_ptr();
            let end=buf.as_ptr_range().end;
            let (ptr,len,cap)=buf.into_raw_parts();
            !ptr.is_null() && ptr==start && ptr.wrapping_add(len).cast_const()==end && len==2 && cap==8
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let a=alloc::vec![1u8,2,3];
            let (_,mut n,_)=a.into_raw_parts();
            n+=1;
            let empty=alloc::vec::Vec::<()>::new();
            let (base,zero,maximum)=empty.into_raw_parts();
            n==4 && zero==0 && maximum==4294967295usize && !base.is_null()
        }
    "#,
    );
}

#[test]
fn boxed_slices_discard_spare_capacity_and_leaked_slices_remain_mutable() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut source=alloc::vec::Vec::<u32>::with_capacity(9);
            source.extend_from_slice(&[5,8,13]);
            let mut slab:alloc::boxed::Box<[u32]>=source.into_boxed_slice();
            slab[2]+=2;
            #[bounded(1)]
            slab.reverse();
            let copied=slab[0];
            let restored=slab.into_vec();
            let round=alloc::vec![1u8,2].into_boxed_slice().into_vec();
            restored.len()==3 && restored.capacity()==3 && copied==15 && restored[2]==5 &&
              round.capacity()==2 && round[0]==1
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let source=alloc::vec![2u8,3,5];
            let first=source.as_ptr();
            let live:&mut [u8]=source.leak();
            let same=live.as_ptr()==first;
            live[0]+=7;
            live.swap(1,2);
            let digits=alloc::vec![7u32].leak();
            digits[0]+=3;
            same && live.len()==3 && live[0]==9 && live[1]==5 && digits[0]==10 &&
                alloc::vec![8u8].into_boxed_slice().len()==1 && alloc::vec![9u8].leak()[0]==9
        }
    "#,
    );
}

#[test]
fn foreign_sources_and_reallocations_are_not_assumed_to_share_an_address() {
    for update in [
        "v.push(7);",
        "v.reserve(8);",
        "v.shrink_to_fit();",
        "let alias=&mut v;alias.reserve_exact(4);",
        "let alias=&mut v;*alias=alloc::vec![9u8];",
        "v=alloc::vec![6u8];",
        "let _=core::mem::replace(&mut v,alloc::vec![3u8]);",
        "let _=core::mem::take(&mut v);",
        "let mut x=alloc::vec![8u8];core::mem::swap(&mut v,&mut x);",
        "if n>0{v.push(9);}",
        "let _=v.try_reserve(n as usize);",
    ] {
        let msg=diagnostic(&format!("#[contract]pub fn run(n:u32){{let mut v=alloc::vec![2u8,3];let p=v.as_ptr();{update} let _=p==v.as_ptr();}}"));
        assert!(msg.contains("can move"), "{update}: {msg}");
    }
    for (source, why) in [
        (
            "let b=v.clone();let _=v.as_ptr()==b.as_ptr();",
            "same allocation",
        ),
        (
            "let b=v.split_off(0);let _=v.as_ptr()==b.as_ptr();",
            "same allocation",
        ),
        (
            "let r=v.as_ptr_range();v.push(1);let _=r.contains(&v.as_ptr());",
            "can move",
        ),
        (
            "let p=v.as_ptr();for _ in 0u32..2{let _=p==v.as_ptr();v.push(2);}",
            "can move",
        ),
        ("let p=v.as_ptr();let _=p as usize;", "p"),
        ("let p=v.as_mut_ptr();let _=*p;", "unsupported unary"),
        (
            "let alias=&v;let _=alias.as_mut_ptr().is_null();",
            "mutable",
        ),
        ("let shared=&v;let x=shared.leak();", "borrowed"),
        (
            "let alias=&mut v;let (p,_,_)=alias.into_raw_parts();",
            "borrowed",
        ),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=alloc::vec![1u8,2];{source}}}"
        ));
        assert!(msg.contains(why), "{source}: {msg}");
    }
}

#[test]
fn consumed_owners_and_bad_bindings_do_not_escape_as_ordinary_values() {
    for (source, why) in [
        ("let (_,_,_)=v.into_raw_parts();v.clear();", "consumed"),
        ("let x=v.leak();let _=v.len();", "consumed"),
        ("let x=v.into_boxed_slice();let _=v.capacity();", "consumed"),
        (
            "let x=v.into_boxed_slice();let y=x.into_vec();let _=x[0];",
            "consumed",
        ),
        ("let raw=v.into_raw_parts();", "destructure"),
        ("let (p,n)=v.into_raw_parts();", "destructure"),
        ("let ((p,n),a,b)=v.into_raw_parts();", "local name"),
        ("let (p,n,n)=v.into_raw_parts();", "distinct"),
        ("let (mut p,_,_)=v.into_raw_parts();", "immutable"),
        ("let x:&[u8]=v.leak();", "Box"),
        ("let x:&mut [u32]=v.leak();", "mismatched"),
        ("let x:&mut u8=v.leak();", "slice element"),
        ("let (a,b)=v.leak();", "directly"),
        (
            "let x:alloc::boxed::Box<u8>=v.into_boxed_slice();",
            "slice element",
        ),
        ("let a=alloc::vec::Vec::new().leak();", "element type"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=alloc::vec![1u8,2];{source}}}"
        ));
        assert!(msg.contains(why), "{source}: {msg}");
    }
}
#[test]
fn spare_capacity_supports_checked_initialization_without_exposing_untouched_memory() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec::Vec::<u32>::with_capacity(4);
            v.push(9);
            let spare=v.spare_capacity_mut();
            let space=spare.len();
            let available=!spare.is_empty();
            let mut effects=0u32;
            let preview=spare[{effects+=1;1}].write({effects+=1;7});
            *preview+=3;
            let value=*preview;
            let again=*spare[1].write(5);
            let original=v[0];
            v.push(11);
            available && space==3 && effects==2 && value==10 && again==5 &&
                original==9 && v.len()==2 && v[1]==11
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec::Vec::<u8>::with_capacity(3);
            let spare=v.spare_capacity_mut();
            let x=spare.write_copy_of_slice(&[2,3,4]);
            x.swap(0,1);
            let first=x[0];
            let second=spare.write_clone_of_slice(&[9;3])[1];
            let one=v.spare_capacity_mut()[0].write(7);
            let old=*one;
            let a=[3u8,5,8];
            let b=v.spare_capacity_mut().write_copy_of_slice(&a);
            let third=b[2];
            first==3 && second==9 && old==7 && third==8 && v.is_empty() && v.capacity()==3
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(index:u32)->bool traps_if{index>=2} ensures{result}{
            let mut values=alloc::vec::Vec::<u32>::with_capacity(2);
            let x=*values.spare_capacity_mut()[index as usize].write(index);
            x==index && values.is_empty()
        }
    "#,
    );
}

#[test]
fn no_spare_reference_can_outlive_the_exclusive_loan_of_its_owner() {
    for (source, why) in [
        (
            "let s=v.spare_capacity_mut();v.push(3);let n=s.len();",
            "borrowed",
        ),
        (
            "let s=v.spare_capacity_mut();let x=s[0].write(2);v.push(3);let n=*x;",
            "borrowed",
        ),
        (
            "let x=v.spare_capacity_mut()[0].write(2);v.clear();let y=*x;",
            "borrowed",
        ),
        (
            "let s=v.spare_capacity_mut();let f=||s.len();v.push(9);let n=f();",
            "borrowed",
        ),
        (
            "let s=v.spare_capacity_mut();let x=s[0].write(2);let y=s[0].write(4);let n=*x;",
            "borrowed",
        ),
        (
            "let s=v.spare_capacity_mut();let again=s;",
            "cannot be copied",
        ),
        ("let s=v.spare_capacity_mut();let x=s[0];", "s"),
        (
            "let s=v.spare_capacity_mut();let x=s.capacity();",
            "only length",
        ),
        (
            "let s=v.spare_capacity_mut();let x=s.write(3);",
            "one spare cell",
        ),
        (
            "let a=[1u32,2];let s=v.spare_capacity_mut();let x=s.write_copy_of_slice(&a);",
            "matching element",
        ),
        (
            "let s=v.spare_capacity_mut();let x=s[0].write_copy_of_slice(&[1u8]);",
            "one spare cell",
        ),
        ("let (a,b)=v.spare_capacity_mut();", "inferred local"),
        ("let result=v.spare_capacity_mut();", "fresh name"),
        ("let s=v.spare_capacity_mut::<u8>();", "spare-capacity"),
    ] {
        let msg = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=alloc::vec::Vec::<u8>::with_capacity(2);{source}}}"
        ));
        assert!(msg.contains(why), "{source}: {msg}");
    }
}

#[test]
fn byte_and_text_pointers_share_utf8_window_origins() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let raw=[97u8,195,169,122];
            let s:&str=str::from_utf8(&raw).expect("valid utf8");
            let bytes:&[u8]=s.as_bytes();
            let mut n=0u32;
            let middle:&str=&s[{n+=1;1}..3];
            let p=s[1..3].as_ptr();
            let end=middle.as_bytes().as_ptr_range().end;
            let literal="aé".as_ptr();
            raw.as_ptr()==s.as_ptr() && s.as_ptr()==bytes.as_ptr() &&
                middle.as_ptr()==p && p==bytes.as_ptr().wrapping_add(1) &&
                end==raw.as_ptr().wrapping_add(3) && !literal.is_null() && n==1
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[0u8,97,98,99];
            let origin=data.as_ptr();
            let s=str::from_utf8_mut(&mut data[1..]).unwrap();
            let p=s.as_mut_ptr();
            let q=s[1..].as_mut_ptr();
            s.make_ascii_uppercase();
            let valid=origin.wrapping_add(1)==p.cast_const() &&
                s.as_bytes().as_ptr()==p.cast_const() && p.wrapping_add(1)==q;
            valid && data[1]==65 && data[3]==67
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(pos:u32)->bool traps_if{pos==2 || pos>3} ensures{result}{
            let s="aé";
            let p=s[pos as usize..].as_ptr();
            p==s.as_ptr().wrapping_add(pos as usize)
        }
    "#,
    );
}

#[test]
fn projected_array_locations_and_zero_sized_element_offsets_are_distinct_cases() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut index=alloc::collections::BTreeMap::from([(1u32,[3u8,4])]);
            let elems=index.get_mut(&1).unwrap();
            let start=elems.as_ptr();
            let p=elems.as_mut_ptr();
            elems[0]+=1;
            start==p.cast_const() && index[&1][0]==4
        }
    "#,
    );
    let err = proof_error(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let items=[();1];
            items.element_offset(&items[0]).is_none()
        }
    "#,
    );
    assert!(err.contains("No successful execution"), "{err}");
}

#[test]
fn text_and_pointer_diagnostics_require_exclusive_access_and_known_origins() {
    for (source, why) in [
        (r#"let mut s="aa";let p=s.as_mut_ptr();"#, "exclusive"),
        (r#"let p="aa".as_mut_ptr();"#, "exclusive"),
        (r#"let s="aa";let p=s[0].as_ptr();"#, "byte range"),
        (r#"let s="aa";let b:&[i32]=s.as_bytes();"#, "annotation"),
        (r#"let s="aa";let b:u32=&s[0..1];"#, "annotation"),
        (r#"let a=[1u32];let p=a.clone().as_ptr();"#, "name"),
        (r#"let a=[1u32];let result=a.as_ptr();"#, "fresh"),
        (r#"let a=[1u32];let p=a.start;"#, "start"),
        (
            r#"let a=[1u32];let b=Some(2u32);let r=b.as_ref().unwrap();let n=a.element_offset(r);"#,
            "allocation",
        ),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn run(){{{source}}}"));
        assert!(err.contains(why), "{source}\n{err}");
    }
}

#[test]
fn boxed_and_leaked_temporaries_only_preserve_initialized_elements() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec![6u8,7,8];
            let _=v.clone().into_boxed_slice();
            let _=v.split_off(2).leak();
            let saved=v.clone().into_boxed_slice().into_vec();
            let last=v.split_off(1).into_boxed_slice();
            v.len()==1 && v[0]==6 && saved.len()==2 && saved[1]==7 && last[0]==7
        }
    "#,
    );
}

#[test]
fn unrelated_receivers_cannot_be_treated_as_initialized_allocations() {
    let mut differences = Vec::new();
    for (source, cause) in [
        ("let x:alloc::boxed::Box=v.into_boxed_slice();", "Box<[T]>"),
        (
            "let x:alloc::boxed::Box<[u8],u8>=v.into_boxed_slice();",
            "Box<[T]>",
        ),
        ("let x=[1u8].leak();", "OwnedText"),
        ("let x=v.into_vec();", "into_vec"),
        ("let x=v.clone().into_vec();", "into_vec"),
        (
            "let x=[1u8].into_boxed_slice().into_vec();",
            "into_boxed_slice",
        ),
        ("let x=[1u8].into_vec();", "into_vec"),
        ("let x=[1u8];let n=x.as_mut_slice().len();", "mutable local"),
        (
            "let s=alloc::vec![2u8].spare_capacity_mut();",
            "spare_capacity_mut",
        ),
        (
            "let mut a=[3u8];let s=a.spare_capacity_mut();",
            "spare_capacity_mut",
        ),
        ("let (p,n,c)=v.clone().into_raw_parts();", "into_raw_parts"),
        (
            "let a=[1u8];let (p,n,c)=a.into_raw_parts();",
            "into_raw_parts",
        ),
        ("let mut shared=&v;let p=shared.as_mut_ptr();", "exclusive"),
        (r#"let text="abc";let c=&text[1];"#, "get_unchecked"),
        ("let x=(&v).into_boxed_slice();", "borrowed"),
        ("let x=(&mut v).leak();", "borrowed"),
        (
            r#"let text="abc";let b:&str=text.as_bytes();"#,
            "annotation",
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut v=alloc::vec![3u8,4];{source}}}"
        ));
        if !err.contains(cause) {
            differences.push(format!("{source}: {err}"));
        }
    }
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}
