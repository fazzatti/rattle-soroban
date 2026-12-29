//! Heap order is observable, including ties and root repairs.
use crate::{diagnostic, model, proof_error};

#[test]
fn heap_order_and_pop_are_independent_of_the_external_vector() {
    model(
        r#"
      use alloc::collections::binary_heap::BinaryHeap as Queue;
      #[contract]pub fn run()->bool ensures{result}{
          let mut q=Queue::from([2u32,7,3,9,5]);
          let top=q.peek().copied();
          let before=q.as_slice();
          let first=before[0]+before[1]+before[2];
          let popped=q.pop();
          q.push(6);
          let layout=q.into_vec();
          top==Some(9u32) && first==19 && popped==Some(9u32) && layout[0]==7 && layout[1]==6 && layout[2]==3 && layout[3]==2 && layout[4]==5
      }
    "#,
    );
}

#[test]
fn multiple_peek_mut_writes_repair_the_original_root() {
    model(
        r#"
      use alloc::collections::BinaryHeap;
      #[contract]pub fn run()->bool ensures{result}{
          let mut q=BinaryHeap::from([8u8,7,4]);
          if let Some(mut root)=q.peek_mut(){*root=2; *root+=1;}
          let all=#[bounded(3)] q.into_sorted_vec();
          all[0]==3 && all[1]==4 && all[2]==7
      }
    "#,
    );
}

#[test]
fn rebuilding_a_suffix_preserves_order_and_swaps_allocations_when_larger() {
    model(
        r#"
      use alloc::collections::BinaryHeap;
      #[contract]pub fn run()->bool ensures{result}{
          let mut current=BinaryHeap::with_capacity(6);
          current.push(7u32);
          let mut incoming=BinaryHeap::from([6u32,8,4]);
          #[bounded(4)] current.append(&mut incoming);
          let amount=#[bounded(4)] current.iter().copied().sum::<u32>();
          let before=current.capacity();
          let mut calls=0u32;
          #[bounded(4)] current.retain(|cost|{calls+=1;*cost<8});
          let ordered=#[bounded(3)] current.into_sorted_vec();
          calls==4 && amount==25 && incoming.is_empty() && incoming.capacity()==6 && before==6 && ordered.capacity()==6 && ordered[0]==4 && ordered[1]==6 && ordered[2]==7
      }
    "#,
    );
}
#[test]
fn empty_drain_new_and_collection_conversions_preserve_capacity_and_types() {
    model(
        r#"
      use alloc::collections::BinaryHeap;
      use alloc::vec::Vec;
      #[contract]pub fn run()->bool ensures{result}{
          let mut current=BinaryHeap::new();
          current.push(4i32);
          let first=current.pop();
          let none=current.pop();
          current.reserve_exact(7);
          #[bounded(3)] current.extend([3i32,-2,10]);
          let drained=current.drain().collect::<Vec<_>>();
          let mut reload:BinaryHeap<i32>=#[bounded(3)] drained.into_iter().collect();
          let cap=reload.capacity();
          let high=reload.pop();
          reload.clear();
          let old=core::mem::take(&mut reload);
          let empty=old.into_vec();
          current.drain();
          first==Some(4i32) && none.is_none() && current.capacity()==7 && current.is_empty() &&
          cap==4 && high==Some(10i32) && empty.capacity()==4 && empty.is_empty() && reload.capacity()==0
      }
    "#,
    );
}
#[test]
fn heapify_array_and_taken_vector_with_explicit_element_types() {
    model(
        r#"
      use alloc::collections::BinaryHeap;
      use alloc::vec::Vec;
      #[contract]pub fn run()->bool ensures{result}{
          let arr=[5u32,6,6,1];
          let mut q=BinaryHeap::<u32>::from(arr);
          let top=q.pop();
          let mut v=Vec::with_capacity(5);
          v.push(2u32);
          let heap=#[bounded(1)] BinaryHeap::from(v);
          let twins=BinaryHeap::from([3u32;2]);
          let same=#[bounded(2)] twins.into_iter().sum::<u32>();
          let more=(1u32..4).collect::<BinaryHeap<_>>();
          top==Some(6u32)&&q.as_slice()[0]==6&&heap.capacity()==5&&same==6&&more.peek().copied()==Some(3u32)
      }
    "#,
    );
}
#[test]
fn unsupported_heap_mutations_reject_before_emission() {
    let err = proof_error(
        r#"
       use alloc::collections::BinaryHeap;
       #[contract]pub fn run()->u32 ensures {result==1}{
           let mut q=BinaryHeap::<u32>::default();
           q.pop().unwrap()
       }
    "#,
    );
    assert!(err.contains("No successful execution"), "{err}");
    let message = diagnostic(
        "#[contract]pub fn run(q:alloc::collections::BinaryHeap<u32>)->u32{q.len() as u32}",
    );
    assert!(message.contains("BinaryHeap is local"), "{message}");
    for (frag, needle) in [
        ("let x=q[0];", "get_unchecked"),
        ("let x=q.get_mut(0).unwrap();", "indexed mutable"),
        ("let x=q.as_mut_slice();", "as_mut_slice"),
        ("for x in q.iter_mut(){*x=8;}", "shared iterators"),
        ("q.drain(..);", "drain"),
        ("q.append(&mut q);", "distinct"),
        ("let x=BinaryHeap::new::<u32>();", "constructor"),
        ("let x=BinaryHeap::<u32>::from(2u32);", "construct"),
        (
            "let a=[3u8]; let x=BinaryHeap::<u32>::from(a);",
            "element type",
        ),
        ("let x=BinaryHeap::<u32>::new_in(7u32);", "constructor"),
        (
            "let x=(2u32..4).collect::<BinaryHeap<u8>>();",
            "element type",
        ),
        ("let owned=q.into_vec();q.clear();", "consumed"),
    ] {
        let msg=diagnostic(&format!("use alloc::collections::BinaryHeap;#[contract]pub fn run(){{let mut q=BinaryHeap::from([3u32,2]);{frag}}}"));
        assert!(msg.contains(needle), "{frag}: {msg}");
    }
}
#[test]
fn symbolic_three_bid_sort_is_a_non_decreasing_permutation() {
    model(
        r#"
        use alloc::collections::BinaryHeap;
        #[contract]pub fn run(a:u32,b:u32,c:u32)->bool ensures{result}{
            let q=BinaryHeap::from([a,b,c]);
            let sorted=#[bounded(3)] q.into_sorted_vec();
            let x=sorted[0];
            let y=sorted[1];
            let z=sorted[2];
            x<=y && y<=z && (
                (x==a && ((y==b && z==c)||(y==c && z==b))) ||
                (x==b && ((y==a && z==c)||(y==c && z==a))) ||
                (x==c && ((y==a && z==b)||(y==b && z==a)))
            )
        }
    "#,
    );
}

#[test]
fn partial_and_reversed_drains_leave_an_empty_owner() {
    model(
        r#"
        use alloc::collections::BinaryHeap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=BinaryHeap::from([3u32,6,5]);
            let mut other=q.clone();
            let first=#[bounded(3)] q.drain().next();
            let reversed=#[bounded(3)] other.drain().rev().fold(0u32,|s,v|s*10+v);
            q.is_empty() && other.is_empty() && first==Some(6u32) && reversed==536
        }
    "#,
    );
}
#[test]
fn transferring_allocations_to_vec_from_owned_or_temporary_heaps() {
    model(
        r#"
       use alloc::collections::BinaryHeap;
       use alloc::vec::Vec;
       fn relay<T>(q:BinaryHeap<T>)->BinaryHeap<T>{q}
       #[contract]pub fn run()->bool ensures{result}{
           let mut q=BinaryHeap::<u32>::with_capacity(11);
           q.push(13u32);
           let bytes=Vec::from(q);
           let typed:BinaryHeap<u32>=BinaryHeap::default();
           let copy=typed.clone().into_vec();
           let sorted=#[bounded(3)] BinaryHeap::from([1u32,3,2]).into_sorted_vec();
           let other=Vec::from((1u32..4).collect::<BinaryHeap<_>>());
           let loaded=relay(BinaryHeap::from([3u32,6]));
           let original=[loaded];
           bytes.capacity()==11 && bytes[0]==13 && copy.is_empty() && copy.capacity()==0 && sorted[2]==3 &&
            sorted.capacity()==3 && other[0]==3 && other.capacity()==3 && original[0].len()==2
       }
    "#,
    );
    for fragment in [
        "let x=Vec::<u8>::from(q);",
        "let x=Vec::from(q);q.pop();",
        "let x=BinaryHeap::from(&[1u32]);",
    ] {
        let err=diagnostic(&format!("use alloc::collections::BinaryHeap; use alloc::vec::Vec;#[contract]pub fn run(){{let mut q=BinaryHeap::from([4u32]);{fragment}}}"));
        assert!(
            err.contains("element type") || err.contains("consumed") || err.contains("owned"),
            "{fragment}: {err}"
        );
    }
}
#[test]
fn updating_a_saved_or_temporary_root_keeps_heap_access_exclusive() {
    model(
        r#"
        use alloc::collections::BinaryHeap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=BinaryHeap::from([9u32,8,3]);
            *q.peek_mut().unwrap()=2;
            let saved=q.peek_mut();
            if let Some(mut root)=saved {
                *root=1;
            }
            let first=q.pop();
            let second=q.pop();
            first==Some(3u32)&&second==Some(2u32)&&q.peek().copied()==Some(1u32)
        }
    "#,
    );
    for (bad,msg) in [
        ("let v=[1u32];let n=v.peek_mut();","peek_mut"),
        ("let v=BinaryHeap::from([1u32]);let n=v.peek_mut();","mutable"),
        ("let mut q=BinaryHeap::from([1u32]);let guard=q.peek_mut();q.push(2u32);let top=guard.unwrap();","borrowed"),
        ("let mut q=BinaryHeap::from([3u32,5]);q.splice(..,[4u32]);","splice"),
        ("let mut q=BinaryHeap::from([1u32]);q.pop_if(|v|true);","pop_if"),
    ] {
        let err=diagnostic(&format!("use alloc::collections::BinaryHeap;#[contract]pub fn run(){{{bad}}}"));
        assert!(err.contains(msg),"{bad}: {err}");
    }
}

#[test]
fn secondary_keys_break_equal_bid_ties_lexicographically() {
    model(
        r#"
        use alloc::collections::BinaryHeap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=BinaryHeap::from([(5u32,1u32),(5u32,3u32),(1u32,9u32)]);
            let (price,seq)=q.pop().unwrap();
            let next=q.peek().copied().unwrap();
            price==5 && seq==3 && next.0==5 && next.1==1
        }
    "#,
    );
}
