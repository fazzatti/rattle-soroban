//! Exercise Rust's owned local Vec separately from SDK contract vectors.
use crate::{diagnostic, model, proof_error};
mod allocated;
mod allocation_sources;
mod capacity;
mod deque;
mod entries;
mod list;
mod ownership;
mod priority;
mod trees;

#[test]
fn resize_evaluates_values_eagerly_and_calls_generators_only_for_growth() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=Vec::from([6u32,7]);
            let mut calls=0u32;
            values.resize(1,{calls+=1;99});
            values.resize(1,{calls+=1;98});
            values.resize_with(4,||{calls+=1;calls*10});
            values.resize_with(3,||{calls+=100;0u32});
            values.resize_with(4,Default::default);
            let mut blank=Vec::new();
            blank.resize(2,5u32);
            let mut other=Vec::new();
            other.resize_with(2,||9u32);
            calls==5 && values.len()==4 && values[0]==6 && values[1]==30 &&
                values[2]==40 && values[3]==0 && blank[1]==5 && other[0]==9
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(n:u32)->u32
        requires{n<=4} ensures{result==n}{
            let mut buf=alloc::vec![1u8];
            #[bounded(4)]
            buf.resize(n as usize,7);
            buf.len() as u32
        }
    "#,
    );
}

#[test]
fn predicates_see_each_item_in_order_and_pop_if_preserves_rejected_edits() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=alloc::vec![2u32,3,4,6];
            let mut trace=0u32;
            #[bounded(4)]
            values.retain(|&x|{trace=trace*10+x;x>2});
            #[bounded(3)]
            values.retain_mut(|x:&mut u32|{*x+=1;*x!=5});
            let no=values.pop_if(|x|{*x*=2;false});
            let yes=values.pop_if(|x|{*x+=1;true});
            let one=values.len()==1 && values[0]==4;
            values.clear();
            let empty=values.pop_if(|_|{trace+=100;true});
            trace==2346 && one && no.is_none() && yes==Some(15u32) && empty.is_none()
        }
    "#,
    );
    let wrong = proof_error(
        r#"
        #[contract]pub fn run()->u32 ensures{result==3}{
            let mut values=alloc::vec![3u32];
            values.pop_if(|x|{*x+=1;false});
            values[0]
        }
    "#,
    );
    assert!(wrong.contains("result"), "{wrong}");
}

#[test]
fn adjacent_comparisons_use_current_then_previous_and_keep_earlier_edits() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut input=alloc::vec![1u32,1,2,1];
            #[bounded(4)] input.dedup();
            let mut values=alloc::vec![1u32,1,2,3];
            let mut calls=0u32;
            let same=|new:&mut u32,prior:&mut u32|{
                calls+=1;
                let eq=*new==*prior;
                *prior+=10;
                *new+=20;
                eq
            };
            #[bounded(4)] values.dedup_by(same);
            input.len()==3 && input[0]==1 && input[1]==2 && input[2]==1 &&
              calls==3 && values.len()==3 && values[0]==21 && values[1]==32 && values[2]==23
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=alloc::vec![10u32,11,20];
            let mut trace=0u32;
            #[bounded(3)]
            values.dedup_by_key(|item|{
                trace=trace*100+*item;
                *item+=1;
                *item/10
            });
            let mut single=alloc::vec![7u32];
            #[bounded(1)]
            single.dedup_by(|a,b| {trace=0;*a==*b});
            trace==11102011 && values.len()==2 && values[0]==12 && values[1]==21
        }
    "#,
    );
}

#[test]
fn inserted_references_update_the_owner_only_until_their_last_use() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let mut v=alloc::vec::Vec::new();
            let tail=v.push_mut(2u32);
            *tail+=3;
            let pos:&mut u32=v.insert_mut({n+=1;0},{n+=10;7u32});
            *pos+=n;
            *v.push_mut(3)+=2;
            *v.insert_mut(1,9)=10;
            v.push_mut(11);
            v.insert_mut(0,0);
            let s=v.as_mut_slice();
            s.swap(0,2);
            s[1]+=2;
            v.as_mut_slice().len()==6 && n==11 && v[0]==10 && v[1]==20 && v[2]==0 &&
                v[3]==5 && v[4]==5 && v[5]==11
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->u32 ensures{result==65}{
            let mut v=alloc::vec::Vec::<u8>::new();
            v.push_mut(b'a').make_ascii_uppercase();
            v[0] as u32
        }
    "#,
    );
}

#[test]
fn flattened_rows_and_overlapping_extensions_read_the_previous_sequence() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let rows=alloc::vec![[1u32,2],[3,4]];
            let mut flat=#[bounded(2)]rows.into_flattened();
            let old=flat.clone();
            flat.extend_from_within(..=2);
            flat.extend_from_within(7..);
            let bytes=alloc::vec![[1u8,255],[2,3]];
            let b=#[bounded(2)]bytes.into_flattened();
            let empty=alloc::vec![[0u8;0];2].into_flattened();
            flat.len()==7 && flat[4]==1 && flat[6]==3 && old.len()==4 &&
                b[1]==255 && b[2]==2 && empty.is_empty()
        }
    "#,
    );
}

#[test]
fn immediate_range_iterators_preserve_removed_values_and_the_remaining_tail() {
    model(
        r#"
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec![1u32,2,3,4,5];
            let drained=v.drain(1..=2).collect::<Vec<_>>();
            let replaced:Vec<u32>=v.splice(1..2,[7u32,8,9]).collect();
            let ok=drained.len()==2 && drained[0]==2 && drained[1]==3 &&
                replaced.len()==1 && replaced[0]==4 && v.len()==5 && v[3]==9 && v[4]==5;
            v.splice(2..4,[10u32]);
            v.drain(..1);
            ok && v.len()==3 && v[0]==7 && v[1]==10 && v[2]==5
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec![0u32,1,2,3,4];
            let mut calls=0u32;
            v.extract_if(..,|n|{calls+=1;*n>0});
            let pulled=#[bounded(3)]v.extract_if(1..4,|n|{
                calls+=1;
                *n+=10;
                *n%2==1
            }).collect::<alloc::vec::Vec<_>>();
            calls==3 && v.len()==3 && v[0]==0 && v[1]==12 && v[2]==4 &&
                pulled.len()==2 && pulled[0]==11 && pulled[1]==13
        }
    "#,
    );
}

#[test]
fn invalid_bounds_borrows_and_callback_signatures_are_diagnosed() {
    for (extra, expected) in [
        ("v.resize(true,1);", "U32"),
        ("v.resize(2,false);", "U32"),
        ("v.resize_with(2,|x|x);", "callback"),
        ("#[bounded(65)]v.retain(|_|true);", "64"),
        ("v.retain(|x:&mut u32|true);", "closure parameter"),
        ("v.retain_mut(|x:&u32|true);", "closure parameter"),
        ("v.retain(|_|v.len()>0);", "mutably borrowed"),
        ("v.pop_if(|x|*x);", "Bool"),
        ("v.dedup_by(|_|true);", "callback"),
        ("v.dedup_by_key(|n:&u32|*n);", "closure parameter"),
        ("v.dedup(|_|true);", "expects 0"),
        ("let x=v.push_mut(1); v.push(2); *x+=1;", "mutably borrowed"),
        (
            "let x=v.insert_mut(1,2); let y=v.len(); *x+=1;",
            "mutably borrowed",
        ),
        ("v.as_mut_slice().push(1);", "cannot resize"),
        ("let x=v.into_flattened();", "fixed arrays"),
        ("v.drain(1);", "Rust range"),
        (
            "let x=v.drain(..).collect::<alloc::vec::Vec<u8>>();",
            "iterator element type",
        ),
        (
            "let x=v.extract_if(..,|_|v.len()>0).collect::<alloc::vec::Vec<_>>();",
            "mutably borrowed",
        ),
        ("v.splice(..,[false]);", "U32"),
        ("#[bounded(1)] v.splice(..,[0u32;2]);", "exceeds its bound"),
        ("v.splice(..,[3u32].iter());", "splice requires owned items"),
    ] {
        let e = diagnostic(&format!(
            "#[contract]pub fn run(){{ let mut v=alloc::vec![2u32];{extra} }}"
        ));
        assert!(e.contains(expected), "{extra} expected {expected} in {e}");
    }
}

#[test]
fn vector_views_require_named_vector_owners_and_valid_method_arguments() {
    for src in [
        "let mut a=[1u32]; let p=a.push_mut(2);",
        "let p=alloc::vec![1u32].push_mut(2);",
        "let mut a=alloc::vec![1u32]; let p=a.push_mut::<u32>(2);",
        "let mut a=alloc::vec![1u32]; let p=a.insert_mut(1);",
        "let mut a=[1u32]; a.drain(..);",
        "alloc::vec![1u32].drain(..);",
    ] {
        let e = diagnostic(&format!("#[contract]pub fn run(){{ {src} }}"));
        assert!(
            e.contains("push_mut")
                || e.contains("insert_mut")
                || e.contains("drain")
                || e.contains("type arguments"),
            "{src} yielded {e}"
        );
    }
}

#[test]
fn symbolic_pop_if_covers_acceptance_rejection_and_word_wraparound() {
    model(
        r#"
        #[contract]pub fn run(n:u32, take:bool)->(u32,u32)
            ensures{result.0==n.wrapping_add(1)}
            ensures{result.1==if take{0u32}else{1u32}}
        {
            let mut v=alloc::vec![n];
            let item=v.pop_if(|x|{*x=x.wrapping_add(1);take});
            let actual=match item { Some(x)=>x,None=>v[0] };
            (actual,v.len() as u32)
        }
    "#,
    );
}

#[test]
fn empty_runs_tail_drains_and_generated_replacements_are_independent() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=alloc::vec::Vec::<u32>::new();
            #[bounded(0)] v.dedup();
            v.splice(..,[3u32;2]);
            v.splice(1..1,4u32..7);
            let removed=v.drain(2..).collect::<alloc::vec::Vec<_>>();
            v.len()==2 && v[0]==3 && v[1]==4 && removed.len()==3 &&
                removed[0]==5 && removed[1]==6 && removed[2]==3
        }
    "#,
    );
}

#[test]
fn adjacent_filters_match_three_separate_loops_including_callback_effects() {
    model(
        r#"
        #[contract]pub fn run(n:u32)->bool ensures{result}{
            let mut a=alloc::vec![n,2u32,2,3,4];
            let mut b=a.clone();
            let mut calls=0u32;
            let mut baseline=0u32;
            #[bounded(5)] a.retain(|&x|x!=3);
            #[bounded(4)] a.retain_mut(|x|{
                calls+=1;
                *x=x.wrapping_add(1);
                *x%2==1
            });
            #[bounded(4)] a.dedup();
            #[bounded(5)] b.retain(|&x|x!=3);
            let survivors=b.len() as u32;
            #[bounded(4)] b.retain_mut(|x|{
                baseline+=1;
                *x=x.wrapping_add(1);
                *x%2==1
            });
            #[bounded(4)] b.dedup();
            a==b && calls==baseline && calls==survivors
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=alloc::vec![1u32,2,2,3];
            let mut trace=0u32;
            #[bounded(4)] a.retain(|x|*x>1);
            #[bounded(4)] a.retain_mut(|x|{
                trace=10*trace+*x;
                *x+=1;
                *x==3
            });
            trace==223 && a.len()==2 && a[0]==3 && a[1]==3
        }
    "#,
    );
}

#[test]
fn adjacent_filters_enforce_each_input_bound_before_their_own_work() {
    // The second pass sees every survivor of retain, even those rejected
    // by retain_mut. The final pass counts items before removing repeats.
    for (first, second, last) in [(1, 2, 2), (2, 1, 2), (2, 2, 1)] {
        model(&format!(
            r#"
            #[contract]pub fn run(extra:bool)->u32 traps_if{{extra}} ensures{{result==1}}{{
                let mut v=alloc::vec![1u32];
                if extra{{v.push(1);}}
                #[bounded({first})]v.retain(|&x|x!=0);
                #[bounded({second})]v.retain_mut(|_|true);
                #[bounded({last})]v.dedup();
                v.len() as u32
            }}
        "#
        ));
    }
    model(
        r#"
        #[contract]pub fn run(n:u32)->u32 traps_if{n!=0} ensures{result==1}{
            let mut v=alloc::vec![n,1u32];
            #[bounded(2)] v.retain(|&x|x!=0);
            #[bounded(1)] v.retain_mut(|x|*x==1);
            v.len() as u32
        }
    "#,
    );
}

#[test]
fn comparisons_with_effects_captures_or_aliases_keep_the_passes_separate() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=alloc::vec![1u32,2];
            let mut t=0u32;
            #[bounded(2)] a.retain(|&x|{t=t*10+x;true});
            #[bounded(2)] a.retain_mut(|x|{t=t*10+*x;true});
            let mut threshold=0u32;
            #[bounded(2)] a.retain(|&x|x!=threshold);
            #[bounded(2)] a.retain_mut(|x|{threshold=2;true});
            let alias=&mut a;
            #[bounded(2)] alias.retain(|&x|x>0);
            #[bounded(2)] alias.retain_mut(|x|{*x+=1;true});
            #[bounded(2)] (&mut a).retain(|&x|x>0);
            #[bounded(2)] a.retain(|x|x==&2u32 || *x==3);
            t==1212 && threshold==2 && a.len()==2 && a[1]==3
        }
    "#,
    );
    for (setup, call) in [
        ("let a=alloc::vec![1u32];", "a.retain_mut(|_|true);"),
        ("let mut a=[1u32];", "a.retain_mut(|_|true);"),
        (
            "let mut a=alloc::vec![1u32];",
            "a.retain_mut(|x:&u32|true);",
        ),
        (
            "let mut a=alloc::vec![1u32];",
            "a.retain_mut(|_|a.len()>0);",
        ),
        ("let mut a=alloc::vec![1u32];", "a.retain_mut(|x|*x);"),
        (
            "let mut a=alloc::vec![1u32];",
            "a.retain_mut(|_|true); #[bounded(65)] a.dedup();",
        ),
    ] {
        let e=diagnostic(&format!(
            "#[contract]pub fn run(){{{setup} #[bounded(1)] a.retain(|&x|x>0); #[bounded(1)] {call} }}"
        ));
        assert!(!e.is_empty());
    }
}

#[test]
fn mixed_annotations_and_nonprimitive_comparisons_stay_independent() {
    for body in [
        "#[bounded(2)] v.retain(|&n|n!=1); v.retain_mut(|_|true);",
        "v.retain(|&n|n!=1); #[bounded(2)] v.retain_mut(|_|true);",
        "#[bounded(2)] v.retain(|&n|n!=1); #[bounded(2)] v.retain_mut(|_|true); v.dedup();",
        "v.retain(|&n|n!=1); v.retain_mut(|_|true); v.dedup();",
        "v.retain(|&n|n+1>1); v.retain_mut(|_|true);",
    ] {
        let src = crate::contract(&format!(
            "#[contract]pub fn run(){{let mut v=alloc::vec![1u32,2];{body}}}"
        ));
        crate::compile_unverified(&src).unwrap();
    }
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut values=alloc::vec![true,false,true];
            #[bounded(3)] values.retain(|&x|x==true);
            #[bounded(2)] values.retain_mut(|v|{*v=false;true});
            values.len()==2 && !values[1]
        }
    "#,
    );
}

#[test]
fn adjacent_filters_and_dedup_retain_type_and_expansion_diagnostics() {
    let bad = diagnostic(
        r#"
        #[contract]pub fn run(){
            let mut a=alloc::vec![1u32,2];
            #[bounded(2)] a.retain(|&x|x!=true);
            #[bounded(2)] a.retain_mut(|_|true);
        }
    "#,
    );
    assert!(bad.contains("Bool"), "{bad}");
    let effects = "count+=1;".repeat(72);
    for op in [
        format!("#[bounded(64)]a.dedup_by(|x,y|{{{effects}*x==*y}});"),
        format!(
            "#[bounded(64)]a.retain(|&x|x!=3);#[bounded(64)]a.retain_mut(|_|{{{effects}true}});"
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut a=alloc::vec![1u32,2];let mut count=0u32;{op}}}"
        ));
        assert!(err.contains("bounded loop expands"), "{err}");
    }
}

#[test]
fn mutable_slice_access_needs_a_writable_owner_even_inside_a_query() {
    for source in [
        "let a=[7u32,8]; let _=a.as_mut_slice();",
        "let frozen=alloc::vec![1u32]; let _=frozen.as_mut_slice();",
        "let a=3u32; a.as_mut_slice();",
    ] {
        let error = diagnostic(&format!("#[contract] pub fn run(){{{source}}}"));
        assert!(
            error.contains("mutable") || error.contains("as_mut_slice"),
            "{source}: {error}"
        );
    }
    let error = diagnostic(
        r#"
        use alloc::vec::Vec;
        #[contract] pub fn run()->u32 {
            let frozen=Vec::from([4u32]);
            frozen.as_mut_slice().len()
        }
    "#,
    );
    assert!(
        error.contains("mutable") || error.contains("as_mut_slice"),
        "{error}"
    );
}
