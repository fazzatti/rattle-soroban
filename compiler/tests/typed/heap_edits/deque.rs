//! The logical order and both physical slices are observable independently.
use crate::{diagnostic, model, proof_error};
use std::collections::VecDeque;

#[test]
fn a_wrapped_queue_exposes_two_disjoint_mutable_windows() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::with_capacity(4);
            q.push_back(2u32);
            q.push_back(3);
            q.push_front(1);
            let (a,b)=q.as_mut_slices();
            a[0]+=6;
            b[1]+=7;
            let (x,y)=q.as_slices();
            x.len()==1 && y.len()==2 && x[0]==7 && y[0]==2 && y[1]==10 &&
              q.capacity()==4 && q.len()==3 && q[0]==7 && q[2]==10
        }
    "#,
    );
}

#[test]
fn insertions_removals_and_predicates_update_exactly_one_edge() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::new();
            *q.push_front_mut(2u8)+=1;
            let item=q.push_back_mut(4);
            *item+=1;
            *q.insert_mut(1,6)+=1;
            q.insert(1,4);
            *q.front_mut().unwrap()+=1;
            *q.back_mut().unwrap()+=1;
            *q.get_mut(2).unwrap()+=1;
            let mut calls=0u32;
            let a=q.pop_front_if(|x|{calls+=1;*x+=1;false});
            let b=q.pop_back_if(|x|{calls+=1;*x+=1;true});
            let c=q.remove(9);
            let d=q.swap_remove_front(1);
            let e=q.swap_remove_back(0);
            let f=q.pop_back();
            let g=q.pop_front_if(|_|{calls+=1;true});
            a.is_none() && b==Some(7u8) && c.is_none() && d==Some(4u8) &&
                e==Some(5u8) && f==Some(8u8) && g.is_none() && q.is_empty() && calls==2
        }
    "#,
    );
}

#[test]
fn rotated_layout_matches_rust_across_growth_shrink_and_compaction() {
    for turn in [0usize, 1, 2, 3, 4, 5] {
        for op in ["grow", "exact", "shrink", "compact", "remove"] {
            let mut q = VecDeque::from([1u32, 2, 3, 4, 5]);
            q.rotate_left(turn);
            let operation = match op {
                "grow" => {
                    q.push_front(6);
                    "q.push_front(6);"
                }
                "exact" => {
                    q.reserve_exact(1);
                    "q.reserve_exact(1);"
                }
                "shrink" => {
                    q.pop_back();
                    q.shrink_to_fit();
                    "q.pop_back();q.shrink_to_fit();"
                }
                "compact" => {
                    q.make_contiguous();
                    q.rotate_right(2);
                    "q.make_contiguous();q.rotate_right(2);"
                }
                _ => {
                    q.remove(2);
                    "q.remove(2);"
                }
            };
            let (a, b) = q.as_slices();
            let items = q
                .iter()
                .enumerate()
                .map(|(i, v)| format!(" && q[{i}]=={v}"))
                .collect::<String>();
            let src = format!(
                r#"
                use alloc::collections::vec_deque::VecDeque;
                #[contract]pub fn run()->bool ensures{{result}}{{
                    let mut q=VecDeque::from([1u32,2,3,4,5]);
                    q.rotate_left({turn});
                    {operation}
                    let (a,b)=q.as_slices();
                    a.len()=={} && b.len()=={} && q.capacity()=={} {items}
                }}
            "#,
                a.len(),
                b.len(),
                q.capacity()
            );
            model(&src);
        }
    }
}

#[test]
fn ring_diagnostics_distinguish_capacity_order_and_receiver_errors() {
    for (op, why) in [
        ("let mut q=VecDeque::<u8>::new();q.push_front();", "expects"),
        ("let mut q=VecDeque::<u8>::new();q.push(1);", "VecDeque"),
        ("let mut q=VecDeque::<u8>::new();q.pop_back(1);", "expects"),
        (
            "let mut q=VecDeque::<u8>::new();q.append(&mut q);",
            "distinct",
        ),
        (
            "let q=VecDeque::from([3u8]);let (a,b)=q.as_mut_slices();",
            "mutable",
        ),
        (
            "let mut q=VecDeque::from([3u8]);let (a,b)=q.as_mut_slices();q.clear();let x=a.len();",
            "borrowed",
        ),
        (
            "let q=alloc::vec![1u8];let (a,b)=q.as_slices();",
            "VecDeque",
        ),
    ] {
        let err = diagnostic(&format!(
            "use alloc::collections::VecDeque;#[contract]pub fn run(){{{op}}}"
        ));
        assert!(err.contains(why), "{op}\n{err}");
    }
    let msg = proof_error(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=alloc::collections::VecDeque::from([1u32,2,3]);
            q.rotate_left(4);
            q.is_empty()
        }
    "#,
    );
    assert!(msg.contains("No successful execution"), "{msg}");
}

#[test]
fn aliases_swaps_moves_and_replacements_transfer_the_head_with_the_buffer() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut one:VecDeque<u32>=VecDeque::from([1,2,3,4]);
            let mut two=VecDeque::from([7u32,8,9]);
            let alias=&mut one;
            alias.rotate_left(1);
            two.rotate_right(1);
            core::mem::swap(&mut one,&mut two);
            let old=core::mem::replace(&mut two,VecDeque::from([6u32]));
            let taken=core::mem::take(&mut one);
            let (a,b)=old.as_slices();
            let (c,d)=taken.as_slices();
            let copy=taken.clone();
            let (e,f)=copy.as_slices();
            a.len()==3 && b.len()==1 && c.len()==1 && d.len()==2 && e.len()==3 && f.len()==0 &&
                two.len()==1 && one.is_empty() && taken.capacity()==3 && old.capacity()==4
        }
    "#,
    );
}

#[test]
fn drains_by_split_and_appending_reset_the_donor_head() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::from([1u32,2,3,4]);
            q.rotate_left(2);
            let mut rest=q.split_off(2);
            let left=rest.capacity();
            rest.rotate_left(1);
            q.append(&mut rest);
            rest.push_back(7);
            rest.push_back(9);
            let (a,b)=rest.as_slices();
            q.swap(0,1);
            let (first,last)=q.as_slices();
            q[0]==4 && q[1]==3 && q[2]==2 && q[3]==1 && left==2 &&
                first.len()==2 && last.len()==2 && a.len()==2 && b.is_empty()
        }
    "#,
    );
}

#[test]
fn growth_failure_and_compaction_keep_mutable_references_live() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::from([1u32,2,3]);
            q.rotate_left(1);
            let failed=q.try_reserve(usize::MAX).is_err();
            let enough=q.try_reserve_exact(2).is_ok();
            let exact=q.capacity();
            q.reserve(4);
            let grown=q.capacity();
            q.shrink_to(4);
            let data=q.make_contiguous();
            data[1]+=6;
            let (a,b)=q.as_slices();
            failed && enough && exact==5 && grown==10 && q.capacity()==4 &&
                a.len()==3 && b.is_empty() && a[1]==9
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=alloc::collections::VecDeque::<()>::new();
            q.push_front(());
            q.push_back(());
            q.make_contiguous();
            let (a,b)=q.as_slices();
            q.capacity()==usize::MAX && a.len()==2 && b.is_empty()
        }
    "#,
    );
}

#[test]
fn bulk_edits_preserve_physical_front_and_logical_iteration_order() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=alloc::collections::VecDeque::new();
            q.resize(3,2u32);
            q.rotate_right(1);
            q.resize_with(4,||3);
            #[bounded(4)] q.retain(|&v|v!=2);
            q.extend([4u32,5]);
            #[bounded(3)] q.retain_mut(|v|{*v+=1;true});
            let mut trace=0u32;
            #[bounded(3)] for &v in q.iter(){trace=trace*10+v;}
            #[bounded(3)] for v in q.iter_mut(){*v+=1;}
            let (a,b)=q.as_slices();
            trace==456 && a.len()==1 && b.len()==2 && q[2]==7
        }
    "#,
    );
}

#[test]
fn reverse_mutable_ranges_use_logical_indices_across_the_ring_boundary() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::from([3u32,4,5,1,2]);
            q.rotate_right(2);
            let mut effects=0u32;
            let mut trace=0u32;
            #[bounded(3)] for x in q.range_mut({effects+=1;1}..={effects+=1;3}).rev(){
                trace=trace*10+*x;
                *x+=1;
            }
            let sum=#[bounded(3)] q.range(1..4).copied().sum::<u32>();
            let present=#[bounded(5)] q.contains(&3);
            let absent=#[bounded(5)] q.contains(&2);
            effects==2 && trace==432 && sum==12 && present && !absent && q[1]==3 && q[3]==5
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(n:u32)->u32 traps_if{n<1 || n>3} ensures{result==n-1}{
            let q=alloc::collections::VecDeque::from([2u8,3,4]);
            let count=#[bounded(3)] q.range(1..n as usize).count();
            count as u32
        }
    "#,
    );
}

#[test]
fn draining_the_shorter_side_moves_the_head_and_preserves_both_surviving_runs() {
    for (start, end) in [
        (0, 0),
        (0, 2),
        (0, 6),
        (1, 2),
        (2, 4),
        (2, 5),
        (4, 6),
        (6, 6),
    ] {
        let mut q = VecDeque::from([4u32, 5, 6, 1, 2, 3]);
        q.rotate_left(3);
        let taken = q.drain(start..end).collect::<Vec<_>>();
        q.push_back(9);
        let (x, y) = q.as_slices();
        let valid = |name: &str, values: Vec<u32>| {
            values
                .into_iter()
                .enumerate()
                .map(|(i, v)| format!(" && {name}[{i}]=={v}"))
                .collect::<String>()
        };
        model(&format!(
            r#"
            #[contract]pub fn run()->bool ensures{{result}}{{
                let mut q=alloc::collections::VecDeque::from([4u32,5,6,1,2,3]);
                q.rotate_left(3);
                let taken=q.drain({start}..{end}).collect::<alloc::vec::Vec<_>>();
                q.push_back(9);
                let (a,b)=q.as_slices();
                a.len()=={} && b.len()=={} && taken.len()=={} {} {}
            }}
        "#,
            x.len(),
            y.len(),
            taken.len(),
            valid("taken", taken),
            valid("q", q.iter().copied().collect())
        ));
    }
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=alloc::collections::VecDeque::from([1u32,2,3,4]);
            let mut trace=0u32;
            #[bounded(3)] for n in q.drain(1..).rev(){trace=trace*10+n;}
            q.drain(..);
            q.push_front(2);
            q.push_back(4);
            let (a,b)=q.as_slices();
            trace==432 && a.len()==1 && b.len()==1
        }
    "#,
    );
}

#[test]
fn binary_search_probes_the_back_slice_first_even_with_duplicate_keys() {
    for target in [0u32, 1, 2, 3, 4, 7, 9] {
        let mut q = VecDeque::from([3u32, 3, 4, 7, 1, 2, 3]);
        q.rotate_right(3);
        let mut index_trace = 0u32;
        let found = q.binary_search_by(|v| {
            index_trace = index_trace * 10 + *v;
            v.cmp(&target)
        });
        let mut cut_trace = 0u32;
        let cut = q.partition_point(|v| {
            cut_trace = cut_trace * 10 + *v;
            *v < target
        });
        let side = if found.is_ok() { "ok" } else { "err" };
        let pos = found.unwrap_or_else(|n| n);
        model(&format!(
            r#"
            #[contract]pub fn run()->bool ensures{{result}}{{
                let mut q=alloc::collections::VecDeque::from([3u32,3,4,7,1,2,3]);
                q.rotate_right(3);
                let target={target}u32;
                let mut trace=0u32;
                let mut seen=0u32;
                let search=q.binary_search_by(|v|{{trace=trace*10+*v;v.cmp(&target)}});
                let bound=q.partition_point(|v|{{seen=seen*10+*v;*v<target}});
                search.{side}()==Some({pos}usize) && bound=={cut} && trace=={index_trace} && seen=={cut_trace}
                    && q.binary_search_by_key(&target,|v|*v).{side}()==Some({pos}usize)
                    && q.binary_search(&target).{side}()==Some({pos}usize)
            }}
        "#
        ));
    }
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let q=alloc::collections::VecDeque::<u32>::new();
            let mut calls=0u32;
            let bound=q.partition_point(|_|{calls+=1;true});
            let value=q.binary_search(&5);
            bound==0 && calls==0 && value.err()==Some(0usize)
        }
    "#,
    );
}

#[test]
fn moving_between_vec_and_queue_preserves_reservation_and_new_views_have_physical_origins() {
    model(
        r#"
        use alloc::collections::VecDeque;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=Vec::<u32>::with_capacity(7);
            v.push(3);
            let mut q=VecDeque::from(v);
            q.push_front(1);
            let (a,b)=q.as_mut_slices();
            let head=a.as_mut_ptr();
            let next=b.as_mut_ptr();
            let alias=&q;
            let (x,y)=alias.as_slices();
            let check=head.cast_const()==x.as_ptr() && next.cast_const()==y.as_ptr() &&
                next.wrapping_add(6)==head && x.len()==1 && y.len()==1;
            let saved=Vec::from(q);
            let blank=VecDeque::from(Vec::<u32>::with_capacity(7));
            check && saved.capacity()==7 && saved[0]==1 && saved[1]==3 && blank.capacity()==7
        }
    "#,
    );
    for (frag,why) in [
        ("let p=q.as_ptr();","two slices"),
        ("let x=alloc::vec::Vec::from(q);q.clear();","consumed"),
        ("let v=alloc::vec![1u8];let u=VecDeque::from(v);let z=v.len();","consumed"),
        ("let (a,b)=q.as_slices();let p=a.as_ptr();q.reserve(8);let (x,y)=q.as_slices();let z=x.as_ptr()==p;","allocation can move")
    ]{
        let err=diagnostic(&format!("use alloc::collections::VecDeque;#[contract]pub fn run(){{let mut q=VecDeque::from([1u8,2]);{frag}}}"));
        assert!(err.contains(why),"{frag}\n{err}");
    }
}

#[test]
fn contiguous_view_preserves_nonzero_head_on_already_contiguous_deque() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=VecDeque::with_capacity(4);
            q.push_back(1u8);
            q.push_back(2);
            q.pop_front();
            let (a,_)=q.as_slices();
            let p=a.as_ptr();
            let contiguous=q.make_contiguous();
            p==contiguous.as_ptr() && contiguous[0]==2
        }
    "#,
    );
}

#[test]
fn deque_windows_are_iterators_not_contiguous_slices() {
    for expr in [
        "let _=q.get(..);",
        "let slice=&mut q[1..];slice[0]=0;",
        "if let Some(slice)=q.get_mut(..){slice[0]=0;}",
    ] {
        let err=diagnostic(&format!("use alloc::collections::VecDeque;#[contract]pub fn run(){{let mut q=VecDeque::from([1u8,2]);{expr}}}"));
        assert!(err.contains("indexes a single element"), "{expr}: {err}");
    }
}

#[test]
fn deque_type_is_local_and_survives_private_generic_substitution() {
    model(
        r#"
        use alloc::collections::VecDeque;
        fn relay<T>(x:T)->T{x}
        #[contract]pub fn run()->bool ensures{result}{
            let q=relay(VecDeque::from([7u32,2]));
            let items=[q];
            items[0].front().copied()==Some(7u32) && items[0].len()==2
        }
    "#,
    );
    let err = diagnostic(
        "#[contract]pub fn run(q:alloc::collections::VecDeque<u32>)->u32{q.len() as u32}",
    );
    assert!(err.contains("VecDeque is local"), "{err}");
}

#[test]
fn draining_a_prefix_rebases_the_first_physical_slice() {
    model(
        r#"
        use alloc::collections::VecDeque;
        #[contract]pub fn run()->bool ensures{result}{
            let data=[2u8,3,4,5];
            let mut q=VecDeque::from(data);
            q.rotate_right(2);
            let first=q.drain(..1).collect::<alloc::vec::Vec<_>>();
            let (a,b)=q.as_slices();
            first.len()==1 && first[0]==4 && a.len()==1 && a[0]==5 && b.len()==2 && b[0]==2
        }
    "#,
    );
}

#[test]
fn deque_predicates_and_range_arguments_require_correct_types() {
    for (expr, reason) in [
        (
            "let n=VecDeque::<u8>::with_capacity();",
            "VecDeque constructor",
        ),
        ("let ok=q.contains(1u8);", "borrowed element"),
        ("let n=q.pop_front_if(|_|1u8);", "Bool"),
        ("q.drain(1usize);", "Rust range"),
        ("q.splice(..,[3u8]);", "splice"),
        ("let n=q.range(1usize).count();", "Rust range"),
        ("let n=q.range::<usize>(1..).count();", "Rust range"),
        ("let item=q.push_mut(3u8);", "push_mut"),
        (
            "let mut a=alloc::vec![1u8];let item=a.push_front_mut(3u8);",
            "push_front_mut",
        ),
        (
            "let mut opaque=VecDeque::from([(1u8,true)]);opaque.rotate_left(1);",
            "ring history",
        ),
    ] {
        let err=diagnostic(&format!("use alloc::collections::VecDeque;#[contract]pub fn run(){{let mut q=VecDeque::from([1u8,2]);{expr}}}"));
        assert!(err.contains(reason), "{expr}: {err}");
    }
}

#[test]
fn zst_ranges_and_drain_keep_rust_physical_slices() {
    let mut q = VecDeque::new();
    q.push_front(());
    q.push_front(());
    q.push_back(());
    q.push_back(());
    let first = q.as_slices().0.len();
    drop(q.drain(..));
    for _ in 0..5 {
        q.push_back(());
    }
    let second = q.as_slices().0.len();
    q.rotate_left(2);
    let third = q.as_slices().0.len();
    model(&format!(
        r#"
      use alloc::collections::VecDeque;
      #[contract]pub fn run()->bool ensures{{result}}{{
          let mut q=VecDeque::<()>::new();
          q.push_front(());
          q.push_front(());
          q.push_back(());
          q.push_back(());
          let (a,_)=q.as_slices();
          let first=a.len();
          q.drain(..);
          for _ in 0u32..5{{q.push_back(());}}
          let (b,_)=q.as_slices();
          let second=b.len();
          q.rotate_left(2);
          let (c,_)=q.as_slices();
          first=={first} && second=={second} && c.len()=={third} && q.capacity()==usize::MAX
      }}
    "#
    ));
}

#[test]
fn nested_conversions_preserve_capacity_and_reset_gaps_only_across_vec() {
    model(
        r#"
      use alloc::collections::VecDeque;
      use alloc::vec::Vec;
      #[contract]pub fn run()->bool ensures{result}{
          let mut v=Vec::<u8>::with_capacity(6);
          v.push(1);
          let mut q=VecDeque::from(Vec::from(v));
          q.push_front(3);
          let shadow=VecDeque::from(VecDeque::from(q));
          let (a,b)=shadow.as_slices();
          let wrapped=a.len()==1 && b.len()==1;
          let restored=VecDeque::from(Vec::from(shadow));
          let (c,d)=restored.as_slices();
          wrapped && c.len()==2 && d.is_empty() && restored.capacity()==6
            && restored.clone().capacity()==2 && VecDeque::<u8>::with_capacity(9).capacity()==9
      }
    "#,
    );
}

#[test]
fn collection_respects_trusted_lengths_drain_minimum_and_direct_owned_transfers() {
    model(
        r#"
        use alloc::collections::VecDeque;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut q:VecDeque<u8>=(1u8..4u8).collect();
            let d=q.drain(1..).collect::<VecDeque<_>>();
            let copy=#[bounded(2)] d.iter().copied().collect::<VecDeque<_>>();
            let middle=#[bounded(2)] d.range(..1).copied().collect::<Vec<_>>();
            let mut v=Vec::<u8>::with_capacity(6);
            v.push(9);
            let mut moved=#[bounded(1)] v.into_iter().collect::<VecDeque<_>>();
            moved.push_front(8);
            let again=#[bounded(2)] moved.into_iter().collect::<VecDeque<_>>();
            let (a,b)=again.as_slices();
            let split=a.len()==1 && b.len()==1;
            let seq=#[bounded(2)] again.into_iter().collect::<Vec<_>>();
            q.capacity()==3 && d.capacity()==8 && copy.capacity()==2 && copy[1]==3 &&
                middle.capacity()==1 && middle[0]==2 && split && seq.capacity()==2 && seq[0]==8 && seq[1]==9
        }
    "#,
    );
}

#[test]
fn owned_iteration_does_not_leave_a_second_live_allocation() {
    for (fragment, reason) in [
        ("let d=q.into_iter().count();let n=q.len();","consumed"),
        ("let d=src.into_values().count();let n=src.len();","consumed"),
        ("let d=q.iter().copied().collect::<VecDeque<i32>>();","element type"),
        ("let d:VecDeque<i32>=q.iter().copied().collect();","element type"),
        ("let d=q.iter().copied().collect::<VecDeque>();","element type"),
        ("let d=q.iter().copied().filter(|_|true).collect::<VecDeque<_>>();let n=d.capacity();","history"),
        ("let v=alloc::vec![1u8];let d=v.into_iter().map(|x|x+1).collect::<VecDeque<_>>();let n=d.capacity();","history"),
    ]{
        let err=diagnostic(&format!("use alloc::collections::{{VecDeque,BTreeMap}};#[contract]pub fn run(){{let q=VecDeque::from([1u8,2]);let src=BTreeMap::from([(1u8,2u8)]);{fragment}}}"));
        assert!(err.contains(reason),"{fragment}: {err}");
    }
}

#[test]
fn exact_iterator_profiles_propagate_through_ordered_and_contiguous_collections() {
    model(
        r#"
        use alloc::collections::{BTreeMap,VecDeque};
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let entries=BTreeMap::from([(7u32,2u32),(1,3)]);
            let keys=#[bounded(2)] entries.keys().copied().collect::<VecDeque<_>>();
            let values=#[bounded(2)] entries.into_values().collect::<VecDeque<_>>();
            let mut v=alloc::vec![1u8,2,3];
            let tail=v.splice(2..,[8u8,9]).collect::<VecDeque<_>>();
            let rest=v.drain(1..).collect::<VecDeque<_>>();
            let literal=[1u8,3,5].into_iter().rev().collect::<Vec<_>>();
            let mut map=BTreeMap::from([(1u32,7u32),(2,8)]);
            let pairs=#[bounded(2)] map.extract_if(..,|k,_|*k==1).collect::<VecDeque<_>>();
            keys.capacity()==2 && keys[0]==1 && values[1]==2 && values.capacity()==2 &&
                tail.capacity()==8 && rest.capacity()==3 && literal.capacity()==3 && literal[0]==5 &&
                pairs.len()==1 && pairs[0].1==7
        }
    "#,
    );
}
