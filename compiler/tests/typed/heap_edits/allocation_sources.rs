//! Preserve allocation observations only for sources with an exact model.
use crate::{diagnostic, model};

#[test]
fn borrowed_arrays_and_owned_temporaries_use_their_actual_lengths() {
    model(
        r#"
      use alloc::vec::Vec;
      use alloc::collections::BinaryHeap;
      use alloc::string::String;
      #[contract]pub fn run()->bool ensures{result}{
          let mut row=[4u8,2,9];
          let width=row.as_mut_slice().len();
          let copy=Vec::from(row);
          let jobs=#[bounded(2)] BinaryHeap::from(alloc::vec![5u32,6]);
          let unit='π';
          let label=String::from(unit);
          let text=String::from_utf16(&[65u16,66]).unwrap();
          width==3 && copy.capacity()==3 && jobs.capacity()==2 && label.capacity()==2 && text.len()==2
      }
    "#,
    );
    model(
        r#"
       #[contract]pub fn run()->bool ensures{result}{
           let mut pairs=alloc::vec![(1u32,2u32)];
           #[bounded(2)] pairs.resize(2,(4u32,5u32));
           pairs[1].1==5
       }
    "#,
    );
}

#[test]
fn collection_guesses_do_not_leak_unknown_allocation_histories() {
    for fragment in [
        "let cursor=[2u32,3].into_iter();let v=cursor.collect::<Vec<_>>();",
        "let value=Some(5u32); let v=value.into_iter().collect::<Vec<_>>();",
    ] {
        let msg = diagnostic(&format!(
            "use alloc::vec::Vec;#[contract]pub fn run(){{{fragment}let n=v.capacity();}}"
        ));
        assert!(msg.contains("capacity"), "{fragment}: {msg}");
    }
}

#[test]
fn nonvector_partition_targets_and_bad_collection_arities_are_diagnosed() {
    for (body, wanted) in [
        (
            "let mut q=VecDeque::from([1u32]); q.extend();",
            "VecDeque extend",
        ),
        (
            "let mut q=VecDeque::from([1u32]); q.truncate();",
            "VecDeque truncate",
        ),
        ("let mut q=LinkedList::from([1u32]); q.clear(3);", "clear"),
        (
            "let x=(0u32..5).partition::<LinkedList<_>,_>(|v|*v>2);",
            "matching",
        ),
    ] {
        let msg = diagnostic(&format!(
            "use alloc::collections::{{VecDeque,LinkedList}};#[contract]pub fn run(){{{body}}}"
        ));
        assert!(msg.contains(wanted), "{body}: {msg}");
    }
}

#[test]
fn large_lexicographic_priorities_obey_the_comparison_expansion_limit() {
    // One binary-tree edge may visit every field on a tie. The cost
    // ceiling applies to all 31 possible edges, even on a small input.
    let fields = "(1u32,2u32,3u32,4u32,5u32,6u32,7u32,8u32)";
    let key = format!("({fields},{fields},{fields},{fields},{fields},{fields})");
    for op in [
        "q.push(k);",
        "let v=q.pop();",
        "if let Some(mut v)=q.peek_mut(){*v=k;}",
    ] {
        let msg=diagnostic(&format!("use alloc::collections::BinaryHeap;#[contract]pub fn run(){{let k={key};let mut q=BinaryHeap::from([k]);{op}}}"));
        assert!(msg.contains("too many instructions"), "{op}: {msg}");
    }
}
