//! A linked list can be traversed in either direction but never indexed.
use crate::{diagnostic, model, proof_error};

#[test]
fn ends_and_aliases_keep_exact_order_across_split_and_append() {
    model(
        r#"
      use alloc::collections::linked_list::LinkedList as List;
      #[contract]pub fn run()->bool ensures{result}{
          let mut log=List::new();
          log.push_front(2u32);
          log.push_back(4);
          *log.push_front_mut(0)+=1;
          let end=log.push_back_mut(6);
          *end-=1;
          *log.front_mut().unwrap()+=2;
          *log.back_mut().unwrap()-=1;
          let mut other=log.split_off(2);
          let sum=#[bounded(2)] other.iter().copied().sum::<u32>();
          other.append(&mut log);
          sum==8 && log.is_empty() && other.len()==4 && other.pop_front()==Some(4u32) &&
              other.pop_back()==Some(2u32) && other.front().copied()==Some(4u32) &&
              other.back().copied()==Some(3u32) && log.pop_front().is_none() && log.pop_back().is_none()
      }
    "#,
    );
}

#[test]
fn mutable_iteration_and_conditional_extraction_observe_each_initialized_item_once() {
    model(
        r#"
      use alloc::collections::LinkedList;
      #[contract]pub fn run()->bool ensures{result}{
          let input=[1u8,2,3,4];
          let mut q=LinkedList::from(input);
          let mut calls=0u32;
          q.extract_if(|v|{calls+=100; *v=0;true});
          #[bounded(4)] for v in q.iter_mut(){ *v+=2; }
          let removed=#[bounded(4)] q.extract_if(|v|{calls+=1; *v+=1; *v%2==1}).collect::<LinkedList<_>>();
          let has=#[bounded(2)] q.contains(&6u8);
          let order=#[bounded(2)] removed.iter().rev().fold(0u32,|n,k|n*10+*k as u32);
          let left=q.front().copied();
          q.clear();
          calls==4 && has && left==Some(4u8) && q.len()==0 && order==75
      }
    "#,
    );
}

#[test]
fn list_from_iterator_inference_references_and_snapshots() {
    model(
        r#"
      use alloc::collections::LinkedList;
      fn relay<T>(v:T)->T{v}
      fn amount<T>(v:LinkedList<T>)->u32{v.len() as u32}
      #[contract]pub fn run()->bool ensures{result}{
          let mut q:LinkedList<u32>=(0u32..3).collect();
          let mut target=LinkedList::default();
          target.extend([8u32,9]);
          target.append(&mut q);
          let all=relay(target.clone());
          let saved=core::mem::take(&mut target);
          let last=#[bounded(5)] saved.into_iter().last();
          let order=LinkedList::from([1u32,2]);
          let bytes=[order];
          amount(all)==5 && last==Some(2u32) && target.is_empty() && bytes[0].len()==2 && q.is_empty()
      }
    "#,
    );
}

#[test]
fn out_of_range_split_traps_and_private_list_rejects_contiguous_operations() {
    let err = proof_error(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=alloc::collections::LinkedList::from([1u32]);
            q.split_off(2).is_empty()
        }
    "#,
    );
    assert!(err.contains("No successful execution"), "{err}");
    let err = diagnostic(
        "#[contract]pub fn run(q:alloc::collections::LinkedList<u32>)->u32{q.len() as u32}",
    );
    assert!(err.contains("LinkedList is local"), "{err}");
    for (fragment, expected) in [
        ("let n=q[0];", "get_unchecked"),
        ("let n=q.get_mut(0).unwrap();", "indexed mutable"),
        ("let a=q.as_slice();", "as_slice"),
        ("q.drain(..);", "drain"),
        ("let n=q.push_mut(7);", "push_mut"),
        ("let n=LinkedList::<u32>::with_capacity(3);", "constructor"),
        ("let n=LinkedList::new::<u32>();", "constructor"),
        (
            "let a=[2u8];let n=LinkedList::<u32>::from(a);",
            "element type",
        ),
        ("q.append(&mut q);", "distinct"),
        ("let n:LinkedList<i32>=(0u32..2).collect();", "element type"),
        (
            "let n=(0u32..2).collect::<LinkedList<i32>>();",
            "element type",
        ),
        ("let n=q.into_iter().count();q.clear();", "consumed"),
    ] {
        let err=diagnostic(&format!("use alloc::collections::LinkedList;#[contract]pub fn run(){{let mut q=LinkedList::from([1u32,2]);{fragment}}}"));
        assert!(err.contains(expected), "{fragment}: {err}");
    }
}
