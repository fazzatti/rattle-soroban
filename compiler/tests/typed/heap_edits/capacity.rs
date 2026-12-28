//! Logical allocation histories for owned Rust vectors on wasm32.
use crate::{diagnostic, model, proof_error};

#[test]
fn exact_reservation_doubling_and_per_element_minimum_match_raw_vec() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract] pub fn run()->bool ensures{result}{
            let mut buf=Vec::<u8>::new();
            let before=buf.capacity();
            buf.reserve(0);
            let zero=buf.capacity();
            buf.push(7);
            let grown=buf.capacity();
            buf.reserve(7);
            let full=buf.capacity();
            buf.reserve(8);
            let doubled=buf.capacity();
            buf.reserve_exact(29);
            let exact=buf.capacity();
            buf.shrink_to(7);
            let spare=buf.spare_capacity_mut().len();
            buf.shrink_to(9);
            let kept=buf.capacity();
            buf.shrink_to_fit();
            before==0 && zero==0 && grown==8 && full==8 && doubled==16 &&
              exact==30 && spare==6 && kept==7 && buf.spare_capacity_mut().is_empty() && buf[0]==7
        }
    "#,
    );
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut calls=0u32;
            let mut values=Vec::with_capacity({calls+=1;1});
            values.push(3u32);
            let started=values.capacity();
            values.insert(1,4);
            let grown=values.capacity();
            values.reserve_exact({calls+=1;1});
            let kept=values.capacity();
            values.shrink_to({calls+=1;0});
            calls==3 && started==1 && grown==4 && kept==4 && values.capacity()==2
        }
    "#,
    );
}

#[test]
fn reserve_failures_preserve_capacity_and_success_returns_the_unit_payload() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=Vec::from([1u32,2]);
            let ok=values.try_reserve_exact(3);
            let initial=values.capacity();
            let large=values.try_reserve(536870910usize);
            let unchanged=values.capacity();
            let overflow=values.try_reserve_exact(4294967295usize);
            let kept=values.capacity();
            values.try_reserve(4).unwrap();
            ok.is_ok() && initial==5 && large.is_err() && unchanged==5 && overflow.is_err() &&
                kept==5 && values.capacity()==10 && values[1]==2
        }
    "#,
    );
    let wrong = proof_error(
        r#"
        #[contract]pub fn run()->u32 ensures{result==4}{
            let values=alloc::vec::Vec::<u32>::with_capacity(1);
            values.capacity() as u32
        }
    "#,
    );
    assert!(wrong.contains("result"), "{wrong}");
}

#[test]
fn snapshots_split_clear_append_and_reborrow_keep_allocations_distinct() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=Vec::<u32>::with_capacity(5);
            values.extend_from_slice(&[3,4,5]);
            let copy=values.clone();
            let mut tail=values.split_off(0);
            let after=values.capacity();
            let exact=tail.capacity();
            values.append(&mut tail);
            tail.clear();
            let alias=&mut values;
            alias.reserve_exact(4);
            let extra=alias.spare_capacity_mut().len();
            values.clear();
            after==5 && exact==3 && copy.capacity()==3 && copy.len()==3 && tail.capacity()==3 &&
            tail.is_empty() && extra==4 && values.capacity()==7 && values.is_empty()
        }
    "#,
    );
}

#[test]
fn assignment_and_push_through_a_borrow_update_the_original_history() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=Vec::from([1u8]);
            values=Vec::with_capacity(4);
            let first=values.capacity();
            let alias=&mut values;
            *alias=alloc::vec![2u8,3];
            *alias.push_mut(4)+=2;
            let grown=values.capacity();
            values.pop();
            let moved=values;
            first==4 && grown==8 && moved.capacity()==8 && moved.len()==2
        }
    "#,
    );
}

#[test]
fn lengths_after_bulk_changes_propagate_to_local_capacity() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract] pub fn run()->bool ensures{result}{
            let mut a=Vec::<u32>::default();
            a.extend(1u32..6);
            let initial=a.capacity();
            a.extend_from_within(1..3);
            let duplicated=a.capacity();
            a.resize(12,6);
            let large=a.capacity();
            a.truncate(1);
            a.splice(0..1,[7,8]);
            let rows=Vec::<[u8;2]>::with_capacity(4);
            let bytes=#[bounded(1)] rows.into_flattened();
            initial==5 && duplicated==10 && large==20 && a.capacity()==20 && bytes.capacity()==8
        }
    "#,
    );
}

#[test]
fn unknown_origins_layouts_and_alias_misuse_fail_closed() {
    for (body, message) in [
        ("let a=Vec::<(u32,bool)>::with_capacity(3);", "layout"),
        (
            "let a:Vec<u32>=(0u32..3).filter(|n|*n>0).collect();let n=a.capacity();",
            "history",
        ),
        (
            "let a=Vec::<u8>::new();let n=a.spare_capacity_mut().len();",
            "mutable",
        ),
        ("let mut a=Vec::<u8>::new();a.reserve();", "expects"),
        ("let a=Vec::<u8>::new();let n=a.capacity(2);", "expects"),
        (
            "let mut a=Vec::<u32>::new();a.extend((0u32..3).filter(|x|*x>0));let c=a.capacity();",
            "exact-size",
        ),
        (
            "let mut a=Vec::<u32>::new();a=(0u32..3).filter(|x|*x>0).collect();let c=a.capacity();",
            "history",
        ),
    ] {
        let err = diagnostic(&format!(
            "use alloc::vec::Vec;#[contract]pub fn run(){{{body}}}"
        ));
        assert!(err.contains(message), "{body}\n{err}");
    }
}

#[test]
fn swap_take_replace_and_moved_closures_preserve_owner_histories() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=Vec::<u8>::with_capacity(7);
            a.push(9);
            let mut b=alloc::vec![1u8,2];
            core::mem::swap(&mut a,&mut b);
            let left=core::mem::replace(&mut a,Vec::with_capacity(3));
            let right=core::mem::take(&mut b);
            a.capacity()==3 && a.is_empty() && b.capacity()==0 && b.is_empty() &&
            left.capacity()==2 && left.len()==2 && right.capacity()==7 && right[0]==9
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=alloc::vec::Vec::<u32>::with_capacity(1);
            let mut emit=move |x:u32|{a.push(x);a.capacity()};
            emit(1)==1 && emit(2)==4
        }
    "#,
    );
}

#[test]
fn zero_size_layouts_use_usize_max_and_detect_only_length_overflow() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=Vec::<()>::with_capacity(2);
            let first=values.capacity();
            values.push(());
            values.reserve(2);
            values.shrink_to_fit();
            let excess=values.try_reserve_exact(4294967295usize);
            first==4294967295usize && values.capacity()==4294967295usize &&
              excess.is_err() && values.spare_capacity_mut().len()==4294967294usize
        }
    "#,
    );
}

#[test]
fn conditional_growth_and_layout_failure_retain_the_correct_path() {
    model(
        r#"
        #[contract]pub fn run(grow:bool)->bool ensures{result}{
            let mut values=alloc::vec![4u32,5];
            if grow { values.push(6); }
            let too_many=values.try_reserve_exact(536870912usize);
            let cap=if grow {4usize}else{2usize};
            values.capacity()==cap && too_many.is_err()
        }
    "#,
    );
    let wrong = proof_error(
        r#"
        #[contract]pub fn run()->u32 ensures{result==0}{
            let mut values=alloc::vec::Vec::<u32>::new();
            values.reserve_exact(536870912usize);
            values.len() as u32
        }
    "#,
    );
    assert!(wrong.contains("No successful execution"), "{wrong}");
}

#[test]
fn temporary_receivers_evaluate_allocations_and_splits_once() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut calls=0u32;
            let fresh=Vec::<u32>::with_capacity({calls+=1;9}).capacity();
            let empty=Vec::<u32>::new().capacity();
            let mut a=alloc::vec![1u32,2,3];
            let copy=a.clone().capacity();
            let tail=a.split_off({calls+=1;1}).capacity();
            let ok=Vec::<u32>::new().try_reserve_exact(4).is_ok();
            let one=alloc::vec![1u8].capacity();
            fresh==9 && empty==0 && copy==3 && tail==2 && calls==2 && ok && one==1 && a.len()==1
        }
    "#,
    );
    let err =
        diagnostic("use alloc::vec::Vec;#[contract]pub fn run(){let n=Vec::new().capacity();}");
    assert!(err.contains("element type"), "{err}");
}

#[test]
fn inference_from_bulk_inputs_does_not_duplicate_source_effects() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut evaluations=0u32;
            let mut values=Vec::with_capacity(2);
            values.extend_from_slice(&[{evaluations+=1;3u8},5]);
            let mut other=Vec::new();
            other.append(&mut values);
            let mut bytes=Vec::new();
            let prefix=[4u8,6];
            bytes.extend_from_slice(&prefix);
            values.is_empty() && values.capacity()==2 && other.capacity()==8 &&
               bytes.capacity()==8 && evaluations==1 && other[0]==3 && bytes[1]==6
        }
    "#,
    );
    let err = diagnostic(
        "use alloc::vec::Vec;#[contract]pub fn run(){let mut v=Vec::new();v.extend_from_slice(&42u32);}"
    );
    assert!(err.contains("element type"), "{err}");
}

#[test]
fn owner_transfers_are_valid_without_capacity_observation() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=alloc::vec![4u8,5];
            let mut b=alloc::vec![3u8];
            core::mem::swap(&mut a,&mut b);
            let first=core::mem::take(&mut a);
            let second=core::mem::replace(&mut b,alloc::vec![6u8]);
            first[0]==3 && a.is_empty() && second[1]==5 && b[0]==6
        }
    "#,
    );
    for (body,msg) in [
        ("let a=if flag{alloc::vec![1u8]}else{alloc::vec![2u8]};let n=a.capacity();","history"),
        ("let mut a=alloc::vec![1u32];let mut b:Vec<u32>=(0u32..3).filter(|n|*n>0).collect();core::mem::swap(&mut a,&mut b);let n=a.capacity();","incomplete"),
        ("let n=[3u32].capacity();","capacity"),
        ("let a=[3u32];let n=a.capacity();","capacity"),
        ("let a=[[3u32]];let n=a.into_flattened();","alloc vector"),
        ("let mut a=3u32;let n=a.as_mut_slice().len();","as_mut_slice"),
    ] {
        let err=diagnostic(&format!("use alloc::vec::Vec;#[contract]pub fn run(flag:bool){{{body}}}"));
        assert!(err.contains(msg),"{body}\n{err}");
    }
}

#[test]
fn named_slice_extensions_preserve_inference_and_logical_capacity() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let seed=[3u8,4];
            let sample=&seed[..];
            let mut v=Vec::new();
            v.extend_from_slice(sample);
            let mut first=Vec::<u8>::with_capacity(2);
            first.spare_capacity_mut().write_copy_of_slice(sample);
            let bytes="xyz".as_bytes();
            let other=Vec::from(seed);
            v.capacity()==8 && v.len()==2 && v[1]==4 && other.capacity()==2 && bytes.len()==3 && first.len()==0
        }
    "#,
    );
}

#[test]
fn unrelated_unwrap_does_not_guess_the_capacity_of_owned_text() {
    let err = diagnostic(
        r#"
        use alloc::string::String;
        #[contract]pub fn run(){
            let owned=Some(String::from("test")).unwrap();
            let n=owned.capacity();
        }
    "#,
    );
    assert!(err.contains("allocation history"), "{err}");
}

#[test]
fn resize_checks_layout_before_calling_the_generator_and_flatten_consumes() {
    for prefix in ["alloc::vec::Vec", "alloc::collections::VecDeque"] {
        let wrong = proof_error(&format!(
            r#"
            #[contract]pub fn run()->u32 ensures{{result==0}}{{
                let mut values={prefix}::<u32>::new();
                #[bounded(1)] values.resize_with(536870912usize,||0u32);
                values.len() as u32
            }}
        "#
        ));
        assert!(wrong.contains("No successful execution"), "{wrong}");
    }
    let err = diagnostic(
        r#"
      #[contract]pub fn run(){
          let v=alloc::vec![[1u32,2]];
          let flat=v.into_flattened();
          let n=v.len();
      }
    "#,
    );
    assert!(err.contains("consumed"), "{err}");
}
