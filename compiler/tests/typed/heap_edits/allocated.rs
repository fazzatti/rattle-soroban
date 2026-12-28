//! Allocation-backed methods on borrowed rows, fixed arrays and local Vec.
use crate::{diagnostic, model, proof_error};

#[test]
fn stable_slice_sorts_keep_input_order_on_ties_and_reuse_the_callback() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut bids=[32u32,11,21,12];
            let mut log=0u32;
            bids.sort_by_key(|x|{log=log*10+*x%10;*x%10});
            let mut tags=[3u32,2,1];
            let mut comparisons=0u32;
            tags.sort_by(|a,b|{comparisons+=1;a.cmp(b)});
            let mut keys=[(3u32,2u32),(1u32,4u32),(1u32,2u32)];
            keys.sort();
            bids[0]==11 && bids[1]==21 && bids[2]==32 && bids[3]==12 &&
             comparisons==3 && tags[0]==1 && tags[2]==3 &&
             log==12121122 && keys[0].1==2 && keys[1].1==4 && keys[2].0==3
        }
    "#,
    );
}

#[test]
fn cached_sort_visits_each_key_once_except_an_empty_or_singleton_slice() {
    model(
        r#"
       use alloc::vec::Vec;
       #[contract]pub fn run()->bool ensures{result}{
           let mut jobs=Vec::from([42u32,11,32,23]);
           let mut calls=0u32;
           #[bounded(4)] jobs.sort_by_cached_key(|x|{calls=calls*10+*x/10;*x%10});
           let mut one=[1u32];
           one.sort_by_cached_key(|x|{calls+=7;*x});
           let mut blank:[u32;0]=[];
           blank.sort_by_cached_key(|x|{calls+=9;*x});
           calls==4132 && jobs[0]==11 && jobs[1]==42 && jobs[2]==32 && jobs[3]==23
       }
    "#,
    );
}

#[test]
fn joined_rows_preserve_empty_boundaries_and_one_evaluation_per_separator() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let rows=[[1u32,2],[3,4],[5,6]];
            let all=rows.concat();
            let mut calls=0u32;
            let parts=rows.join(&{calls+=1;9u32});
            let sep=[8u32,7];
            let legacy=rows.connect(sep.as_slice());
            let empty:[[u32;1];0]=[];
            let blank=empty.join(&{calls+=1;2u32});
            calls==2 && blank.is_empty() && all.len()==6 && all[4]==5 &&
             parts.capacity()==8 && parts[2]==9 && parts[5]==9 &&
             legacy.len()==10 && legacy[2]==8 && legacy[3]==7 && legacy[7]==7
        }
    "#,
    );
}

#[test]
fn repeat_and_ascii_copy_create_distinct_storage_and_check_capacity() {
    model(
        r#"
       #[contract]pub fn run()->bool ensures{result}{
          let row=[b'Z',b'a',0xffu8];
          let lower=row.to_ascii_lowercase();
          let upper=row.as_slice().to_ascii_uppercase();
          let mut copies=row.repeat(3);
          copies[0]=1;
          let empty=row.repeat(0);
          let vals=[4u32,5];
          let other=vals.repeat(5);
          lower[0]==b'z' && lower[1]==b'a' && upper[1]==b'A' && upper[2]==255 &&
          copies.capacity()==9 && copies[6]==b'Z' && copies[8]==255 && row[0]==b'Z' &&
          empty.len()==0 && other.len()==10 && other[0]==4 && other[9]==5
       }
    "#,
    );
    let e=proof_error("#[contract]pub fn bad()->u32 ensures{result>0}{let a=[2u32];a.repeat(usize::MAX).len() as u32}");
    assert!(e.contains("No successful execution"), "{e}");
}

#[test]
fn allocation_methods_reject_incompatible_elements_or_missing_inputs() {
    for (fragment, cause) in [
        ("let a=[1u32,2];let n=a.to_ascii_uppercase();", "u8"),
        ("let a=[1u32,2];let n=a.concat();", "rows"),
        ("let a=[[1u8,2]];let n=a.join(3u8);", "borrowed"),
        ("let a=[[1u8,2]];let n=a.join(&3u32);", "separator"),
        ("let a=[true];let n=a.repeat();", "repeat"),
        (
            "let mut a=[true];a.sort_by_cached_key();",
            "sort_by_cached_key",
        ),
    ] {
        let err = diagnostic(&format!("#[contract]pub fn run(){{{fragment}}}"));
        assert!(err.contains(cause), "{fragment}: {err}");
    }
}

#[test]
fn mixed_row_lengths_keep_their_own_contents_and_share_the_maximum_bound() {
    model(
        r#"
       #[contract]pub fn run()->bool ensures{result}{
           let labels=["","cat","π",""];
           let title=labels.join("🌜");
           let plain=labels.concat();
           let mut first=0u32;
           let short=[2u8];
           let wide=[3u8,4,5];
           let blank:[u8;0]=[];
           let rows=[short.as_slice(), {first+=1;wide.as_slice()},blank.as_slice()];
           let marker=[11u8,12];
           let result_bytes=rows.join(marker.as_slice());
           let all=rows.concat();
           title.as_str()=="🌜cat🌜π🌜" && plain.as_str()=="catπ" &&
             first==1 && all.len()==4 && all[1]==3 && all[3]==5 &&
             result_bytes.len()==8 && result_bytes[1]==11 && result_bytes[7]==12 &&
             title.capacity()==17 && plain.capacity()==5
       }
    "#,
    );
    let err = diagnostic("#[contract]pub fn run(){let bad=[\"one\",true];}");
    assert!(err.contains("Text"), "{err}");
}

#[test]
fn borrowed_and_dynamic_sorts_use_the_full_logical_length_and_tuple_keys() {
    model(
        r#"
      use alloc::vec::Vec;
      #[contract]pub fn run()->bool ensures{result}{
          let mut items=Vec::from([32u32,11,12,21]);
          let mut calls=0u32;
          #[bounded(4)] items.sort_by_key(|x|{calls+=1;(*x%10,*x/10)});
          let mut fixed=[9u32,4,3,1,8];
          let window=&mut fixed[1..4];
          window.sort_by_cached_key(|v| (*v%2,*v));
          let mut mixed=Vec::from([4u8,2,5]);
          #[bounded(3)] mixed.sort_by(|a,b|b.cmp(a));
          items[0]==11 && items[1]==21 && items[2]==12 && items[3]==32 && calls==12 &&
              fixed[0]==9 && fixed[1]==4 && fixed[2]==1 && fixed[3]==3 && fixed[4]==8 &&
              mixed[0]==5 && mixed[1]==4 && mixed[2]==2
      }
    "#,
    );
}

#[test]
fn repeat_counts_and_join_separators_are_checked_before_copying() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let input=[7u8,8];
            let mut calls=0u32;
            let repeated=input.repeat({ calls+=1;3usize });
            let labels=["x","yz"];
            let result_text=labels.connect("|");
            let empty:[u8;0]=[];
            let huge=empty.repeat(usize::MAX);
            calls==1 && repeated.len()==6 && repeated[4]==7 && result_text.as_str()=="x|yz" &&
                huge.is_empty()
        }
    "#,
    );
    let bad = diagnostic("#[contract]pub fn run(){let a=[alloc::vec![1u32]];let b=a.repeat(2);}");
    assert!(bad.contains("Copy"), "{bad}");
}

#[test]
fn comparison_and_key_generation_enforce_independent_expansion_budgets() {
    let callback = "let _=*x;".repeat(180);
    for op in [
        format!("sort_by_cached_key(|x|{{{callback} *x}})"),
        "sort()".to_string(),
    ] {
        let bad = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut q=alloc::vec![3u32,2,1];#[bounded(64)] q.{op};}}"
        ));
        assert!(bad.contains("too many instructions"), "{bad}");
    }
}
