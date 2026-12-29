//! Owned ordered collections never inherit SDK Map or Vec semantics.
use crate::{diagnostic, model, proof_error};

#[test]
fn duplicate_keys_insert_replace_and_remove_against_the_old_value() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet as Set};
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(3i32,7u32),(-1,8),(3,9)]);
            let snapshot=m.clone();
            let old=m.insert(-1,10);
            let absent=m.insert(5,4);
            let present=m.remove(&3).is_some();
            let gone=m.remove(&3).is_none();
            let entry=m.remove_entry(&5).unwrap();
            let mut keys=Set::from([3i32,1,3,2]);
            let new=keys.insert(4);
            let unchanged=keys.insert(1);
            let previous=keys.replace(1);
            let taken=keys.take(&2);
            let found=keys.remove(&3);
            let missing=keys.remove(&3);
            snapshot.len()==2 && snapshot[&3]==9 && snapshot[&-1]==8 &&
                old==Some(8u32) && absent.is_none() && present && gone &&
                entry.0==5 && entry.1==4 && m.len()==1 && m[&-1]==10 &&
                new && !unchanged && previous==Some(1i32) && taken==Some(2i32) &&
                found && !missing && keys.len()==2 && keys.contains(&4) && !keys.contains(&2)
        }
    "#,
    );
}

#[test]
fn inference_aliases_and_lookups_preserve_one_evaluation_per_argument() {
    model(
        r#"
        use alloc::collections::btree_map::BTreeMap as Index;
        use alloc::collections::btree_set::BTreeSet;
        #[contract]pub fn run(k:u32)->bool ensures{result}{
            let mut m=Index::new();
            let mut set=BTreeSet::default();
            let mut n=0u32;
            m.insert({n+=1;k},{n*=2;n});
            set.insert(k);
            let val=m.get(&{n+=1;k}).copied();
            let pair=m.get_key_value(&k).unwrap();
            let ok=m.contains_key(&k) && val==Some(2u32) && pair.0==k && pair.1==2 &&
                set.get(&k).copied()==Some(k) && n==3;
            m.clear();
            set.clear();
            ok && m.is_empty() && set.is_empty()
        }
    "#,
    );
}

#[test]
fn optional_payloads_stay_distinct_from_absence_and_missing_indexing_traps() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run(k:i32)->bool traps_if{k!=1} ensures{result}{
            let mut m:BTreeMap<i32,Option<u32>>=Default::default();
            let old=m.insert(1,None);
            let found=m.get(&1).copied();
            let missing=m.get(&3).copied();
            let certain=m[&k];
            old.is_none() && found.is_some() && found.unwrap().is_none() &&
                missing.is_none() && certain.is_none()
        }
    "#,
    );
    let e = proof_error(
        r#"
        #[contract]pub fn run()->u32 ensures{result==1}{
            let mut m=alloc::collections::BTreeMap::from([(2u32,1u32)]);
            m.insert(2,3);
            m[&2]
        }
    "#,
    );
    assert!(e.contains("result"), "{e}");
}

#[test]
fn invalid_ordered_collection_types_and_misuse_are_diagnosed() {
    for (src, msg) in [
        ("let a=BTreeMap::new();", "concrete types"),
        ("let a=BTreeSet::<u32,u32>::new();", "BTreeSet"),
        ("let a=BTreeSet::<Option<u32>>::new();", "Rust Ord"),
        ("let a=BTreeSet::<u32>::new(); a.insert(3);", "mutable"),
        ("let a=BTreeMap::from([1u32]);", "pairs"),
        ("let a=BTreeSet::from([1u32]); a.get(1);", "borrowed key"),
        (
            "let a=BTreeMap::from([(3u32,4u32)]); a.keys();",
            "ordered collection",
        ),
        (
            "let a=BTreeMap::from([(3u32,4u32)]); a.contains(&3);",
            "ordered collection",
        ),
        ("let a=BTreeMap::<u32,u32>::new(1);", "constructor"),
        (
            "let mut a=BTreeSet::from([1u32]); a.remove(&1).is_some();",
            "bool",
        ),
    ] {
        let e = diagnostic(&format!(
            "use alloc::collections::{{BTreeMap,BTreeSet}}; #[contract]pub fn run(){{{src}}}"
        ));
        assert!(e.contains(msg), "{src} got {e}");
    }
    let e = diagnostic("#[contract]pub fn run(input:alloc::collections::BTreeSet<u32>){}");
    assert!(e.contains("local"), "{e}");
}

#[test]
fn entries_keep_the_key_stable_and_run_eager_lazy_and_occupied_callbacks_in_order() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::<i32,u32>::new();
            let mut n=0u32;
            *m.entry({n+=1;-1}).or_insert({n*=2;n})+=1;
            m.entry(-1).and_modify(|value|{n+=*value;*value+=2;}).or_insert({n*=2;90});
            let v=m.entry(-1).or_insert_with(||{n+=100;99});
            *v+=1;
            m.entry(2).and_modify(|_|{n=0;}).or_insert_with_key(|k|{n+=*k as u32;n});
            m.entry(3).or_default();
            let mut k=-1i32;
            let pending=m.entry(k).or_insert(0);
            k=3;
            *pending+=5;
            n==12 && m[&-1]==11 && m[&2]==12 && m[&k]==0 && m.len()==3
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(k:i32)->bool ensures{result}{
            let mut m=alloc::collections::BTreeMap::new();
            let mut calls=0u32;
            *m.entry(k).or_insert_with(||{calls+=1;2u32})+=1;
            if let Some(v)=m.get_mut(&k){ *v+=3; }
            *m.get_mut(&k).unwrap()+=1;
            let x=m.get_mut(&k).map(|v|{*v*=2;*v});
            m[&k]==14 && calls==1 && x==Some(14u32)
        }
    "#,
    );
}

#[test]
fn rank_distinguishes_signed_keys_duplicate_updates_and_conditional_deletions() {
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run(x:i32)->bool ensures{result}{
            let mut s=BTreeSet::from([0i32,x,0]);
            let first=s.first().copied();
            let last=s.last().copied();
            let lo=s.pop_first();
            let hi=s.pop_last();
            first==Some(x.min(0)) && last==Some(x.max(0)) && lo==first &&
                hi==if x==0{None}else{last} && s.is_empty() && s.pop_first().is_none()
        }
    "#,
    );
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run(remove:bool)->bool ensures{result}{
            let mut m=BTreeMap::from([(3i32,7u32),(-1,8),(3,9),(1,4)]);
            if remove {m.remove(&-1);}
            let lo=m.first_key_value().unwrap();
            let hi=m.last_key_value().unwrap();
            let popped=m.pop_last().unwrap();
            let left=m.pop_first().unwrap();
            lo.0==if remove{1i32}else{-1i32} && hi.0==3 && hi.1==9 &&
              popped.0==3 && popped.1==9 && left.0==lo.0 && m.len()==if remove{0}else{1}
        }
    "#,
    );
}

#[test]
fn traversal_and_collect_use_sorted_unique_keys_and_the_last_value() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(2i32,2u32),(-1,1),(3,3)]);
            let mut trace=0i32;
            #[bounded(3)] for (&k,&v) in &m {trace=trace*10+k+v as i32;}
            #[bounded(3)] for (k,v) in m.iter_mut(){*v+=(*k+1) as u32;}
            #[bounded(3)] for v in m.values_mut(){*v+=1;}
            let mut keys=0i32;
            #[bounded(3)] for &key in m.keys().rev(){keys=keys*10+key;}
            let sum=#[bounded(3)] m.values().copied().sum::<u32>();
            let owned=#[bounded(3)] m.clone().into_iter().collect::<BTreeMap<_,_>>();
            let a=[4i32,1,2,1];
            let set:BTreeSet<i32>=a.into_iter().collect();
            let mut seq=0i32;
            #[bounded(3)] for &key in set.iter(){seq=seq*10+key;}
            trace==46 && keys==319 && sum==16 && seq==124 && owned[&2]==6
        }
    "#,
    );
}

#[test]
fn a_wrong_assumption_about_order_is_refuted() {
    let e = proof_error(
        r#"
        #[contract]pub fn run()->i32 ensures{result==3}{
            let mut keys=alloc::collections::BTreeSet::from([3i32,-1,1]);
            keys.pop_first().unwrap()
        }
    "#,
    );
    assert!(e.contains("result"), "{e}");
}

#[test]
fn shared_getters_carry_the_reference_depth_through_matches_and_combinators() {
    model(
        r#"
        use alloc::collections::{BTreeSet,BTreeMap};
        #[contract]pub fn run()->bool ensures{result}{
            let values=BTreeMap::from([(3u32,4u32),(5,8)]);
            let ids=BTreeSet::from([1u32,3,7]);
            let lower=ids.first().unwrap();
            let key=ids.get(&3).unwrap();
            let a=match values.get(key){Some(&v)=>v,None=>0u32};
            let b=ids.last().map(|&n|n+1);
            let c=values.get(&5).is_some_and(|n|*n==8);
            *lower==1 && a==4 && b==Some(8u32) && c
        }
    "#,
    );
}

#[test]
fn batch_changes_respect_sorted_snapshots_and_replace_on_duplicate_keys() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(3i32,40u32),(1,20)]);
            let mut other=BTreeMap::from([(2i32,30u32),(3,50)]);
            #[bounded(2)] m.append(&mut other);
            let before=m.clone();
            let mut calls=0u32;
            #[bounded(3)] m.retain(|&k,v|{calls=10*calls+k as u32;*v+=1;k!=2});
            let mut hi=#[bounded(2)] m.split_off(&3);
            hi.extend([(4i32,60u32),(4,61)]);
            before[&3]==50 && other.is_empty() && calls==123 && m.len()==1 && m[&1]==21 &&
                hi.len()==2 && hi[&3]==51 && hi[&4]==61 && !m.contains_key(&3)
        }
    "#,
    );
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run()->bool ensures{result}{
            let mut keys=BTreeSet::new();
            keys.extend([3i32,-1,1,2,1]);
            let mut high=#[bounded(4)] keys.split_off(&2);
            #[bounded(2)] high.retain(|&x|x!=2);
            #[bounded(1)] keys.append(&mut high);
            high.is_empty() && keys.len()==3 && keys.first().copied()==Some(-1i32) &&
                keys.last().copied()==Some(3i32) && !keys.contains(&2)
        }
    "#,
    );
}

#[test]
fn key_ranges_match_included_excluded_and_unbounded_endpoints() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        use core::ops::Bound::{Excluded,Included,Unbounded};
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(3u32,30u32),(1,10),(2,20)]);
            let mut n=0u32;
            #[bounded(3)] for (&key,v) in m.range_mut((Excluded(1),Included(3))){
                *v+=key;
                n=10*n+key;
            }
            let keys=BTreeSet::from([2u32,4,6,8]);
            let mut sum=0u32;
            #[bounded(4)] for &n in keys.range(2..=6).rev(){sum=10*sum+n;}
            let tail=#[bounded(4)] keys.range((Included(4),Unbounded)).count();
            let heads=#[bounded(4)] keys.range(..6).count();
            let mut trace=0u32;
            #[bounded(3)] for (&k,&v) in m.range(1..3){trace+=k+v;}
            n==23 && m[&1]==10 && m[&2]==22 && m[&3]==33 &&
                sum==642 && tail==3 && heads==2 && trace==35
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(a:i32,b:i32)->u32 traps_if{a>b}{
            let keys=alloc::collections::BTreeSet::from([2i32]);
            let n=#[bounded(1)] keys.range(a..b).count();
            n as u32
        }
    "#,
    );
}

#[test]
fn extract_if_visits_only_selected_entries_and_keeps_edits_on_both_paths() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(3u32,30u32),(2,20),(1,10)]);
            let mut n=0u32;
            m.extract_if(..,|_,_|{n=99;true});
            let mut removed=#[bounded(3)] m.extract_if(2..,|k,v|{
                n=10*n+*k;
                *v+=1;
                *k==2
            }).collect::<BTreeMap<_,_>>();
            let mut s=BTreeSet::from([1u32,3,4,5]);
            let evens=#[bounded(4)] s.extract_if(..,|x|*x%2==0).collect::<alloc::vec::Vec<_>>();
            let pair=removed.pop_first().unwrap();
            n==23 && m[&1]==10 && m[&3]==31 && !m.contains_key(&2) &&
                pair.0==2 && pair.1==21 && evens.len()==1 && evens[0]==4 && s.len()==3
        }
    "#,
    );
}

#[test]
fn set_algebra_merges_both_tails_in_order_without_duplicate_callbacks() {
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run()->bool ensures{result}{
            let a=BTreeSet::from([2u32,1,4]);
            let b=BTreeSet::from([2u32,3,6]);
            let mut trace=0u32;
            #[bounded(5)] for &x in a.union(&b){trace=trace*10+x;}
            let only_a=#[bounded(5)] a.difference(&b).copied().collect::<BTreeSet<_>>();
            let both=#[bounded(5)] a.intersection(&b).copied().sum::<u32>();
            let mut either=0u32;
            #[bounded(5)] for &n in b.symmetric_difference(&a){either=10*either+n;}
            let subset=#[bounded(2)] only_a.is_subset(&a);
            let superset=#[bounded(2)] a.is_superset(&only_a);
            let separate=#[bounded(2)] only_a.is_disjoint(&b);
            let shared=#[bounded(3)] a.is_disjoint(&b);
            trace==12346 && both==2 && only_a.len()==2 && only_a.contains(&1) &&
               only_a.contains(&4) && either==1346 && subset && superset && separate && !shared
        }
    "#,
    );
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run()->bool ensures{result}{
            let a=BTreeSet::from([1u32,3,5]);
            let empty=BTreeSet::<u32>::new();
            let mut calls=0u32;
            let total=#[bounded(2)] empty.union(&a).map(|&x|{calls+=1;x}).take(2).sum::<u32>();
            let copy=#[bounded(3)] a.difference(&empty).copied().sum::<u32>();
            let none=#[bounded(0)] a.intersection(&empty).count();
            calls==2 && total==4 && copy==9 && none==0
        }
    "#,
    );
}

#[test]
fn array_variables_and_tuple_elements_are_evaluated_once_in_source_order() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let mut x=1u32;
            let existing=(1u32,2u32);
            let values=BTreeMap::from([existing,(2,{x+=1;x}),{x*=2;(3u32,x)}]);
            let pairs=[(1u32,2u32),(4,7)];
            let other=BTreeMap::from(pairs);
            let keys=BTreeSet::from([1u32;3]);
            let mut ids=0u32;
            #[bounded(2)]for k in other.into_keys(){ids+=k;}
            let sum=#[bounded(3)]values.into_values().sum::<u32>();
            x==4 && sum==8 && ids==5 && keys.len()==1
        }
    "#,
    );
}

#[test]
fn occupied_endpoints_and_chained_entries_propagate_edits_to_the_owner() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::from([(1u32,10u32),(3,12)]);
            let lo=*m.first_entry().unwrap().key();
            let hi=*m.last_entry().expect("last").get();
            let some=m.first_entry().is_some();
            *m.first_entry().unwrap().get_mut()+=3;
            let last=m.last_entry().unwrap().into_mut();
            *last+=2;
            let old=m.first_entry().unwrap().insert(20);
            let gone=m.last_entry().unwrap().remove_entry();
            let only=m.first_entry().unwrap().remove();
            let none=m.last_entry().is_none();
            let mut effects=0u32;
            let new=*m.entry({effects+=1;2}).key();
            m.entry(2).and_modify(|_|{effects+=100;});
            m.entry(2).insert_entry(7);
            m.entry(2).and_modify(|v|{*v+=1;}).and_modify(|v|{*v*=2;});
            let changed=m[&2];
            let overwritten=m.entry(2).insert_entry(30).insert(41);
            let key=*m.entry(2).and_modify(|v|{*v+=1;}).key();
            *m.entry(4).insert_entry(10).into_mut()+=3;
            lo==1 && hi==12 && some && old==13 && gone.0==3 && gone.1==14 && only==20 &&
                none && effects==1 && new==2 && changed==16 && overwritten==30 &&
                key==2 && m[&2]==42 && m[&4]==13
        }
    "#,
    );
    model(
        r#"
        #[contract]pub fn run(make:bool)->u32 traps_if{!make} ensures{result==7}{
            let mut m=alloc::collections::BTreeMap::<i32,u32>::new();
            if make{m.insert(0,7);}
            m.first_entry().unwrap().remove()
        }
    "#,
    );
}

#[test]
fn loans_arity_and_ranges_are_checked_before_lowering_a_tree_update() {
    for (src, msg) in [
        (
            "let p=m.entry(2).or_insert(4);m.clear();*p+=1;",
            "mutably borrowed",
        ),
        (
            "let p=m.first_entry().unwrap().into_mut();m.clear();*p+=1;",
            "mutably borrowed",
        ),
        (
            "let p=m.get_mut(&2).unwrap();m.insert(2,5);*p+=1;",
            "mutably borrowed",
        ),
        ("m.entry(2).or_insert_with(||m.len());", "mutably borrowed"),
        (
            "m.entry(2).and_modify(|v|{m.clear();});",
            "mutably borrowed",
        ),
        ("m.entry(1).or_insert_with_key(|k|false);", "U32"),
        (
            "let mut n=BTreeMap::new();n.entry(1u32).or_default();",
            "value type",
        ),
        ("m.append(&mut m);", "distinct source"),
        ("m.append(&mut s);", "HeapMap"),
        ("m.retain(|k,v|{m.remove(k);true});", "mutably borrowed"),
        ("m.retain(|k,v:&u32|true);", "closure parameter"),
        ("s.entry(1).or_insert(3);", "BTreeMap"),
        ("for x in s.iter_mut(){}", "mutable keys"),
        ("for x in m.iter_mut(){}", "destructure"),
        ("for (_, &v) in m.iter_mut(){}", "by name"),
        ("for x in m.range(true){}", "range bounds"),
        ("for x in m.range((1,2)){}", "Included"),
        ("for x in m.range((Unbounded,Bad(3))){}", "Included"),
        ("for x in m.keys(1){}", "expects 0"),
        ("for x in m.values().iter(){}", "direct ordered"),
        ("for x in s.union(&s).rev(){}", "ascending order"),
        ("let x=s.union(&s).collect::<BTreeSet<_>>();", "copied"),
        (
            "let x=[1u32].into_iter().collect::<BTreeSet<i32>>();",
            "element type",
        ),
        (
            "let x=[1u32].into_iter().collect::<BTreeSet>();",
            "type arguments",
        ),
        (
            "let x:BTreeSet<i32>=[1u32].into_iter().collect();",
            "annotation",
        ),
        ("let x=BTreeSet::from([]);", "concrete type arguments"),
        ("let x=BTreeSet::<u32>::from(3u32);", "array"),
        ("let x=BTreeMap::<u32,u32>::new::<u32>();", "constructor"),
    ] {
        let e=diagnostic(&format!(
            "use alloc::collections::{{BTreeMap,BTreeSet}}; #[contract]pub fn run(){{let mut s=BTreeSet::from([1u32]);let mut m=BTreeMap::from([(2u32,3u32)]);{src}}}"
        ));
        assert!(e.contains(msg), "{src} expected {msg} in {e}");
    }
}

#[test]
fn moving_into_an_empty_destination_enforces_the_source_bound() {
    model(
        r#"
        #[contract]pub fn run(extra:bool)->bool traps_if{extra} ensures{result}{
            let mut target=alloc::collections::BTreeSet::<u32>::new();
            let mut source=alloc::collections::BTreeSet::from([1u32]);
            if extra{source.insert(2);}
            #[bounded(1)]target.append(&mut source);
            target.contains(&1) && source.is_empty()
        }
    "#,
    );
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=BTreeMap::new();
            let mut src=BTreeMap::from([(1i32,1u32),(2,2)]);
            #[bounded(2)] a.append(&mut src);
            #[bounded(2)] src.extend(a.iter());
            let edge=*a.first_key_value().unwrap().1;
            src[&2]==2 && a[&1]==edge && *a.get_key_value(&1).unwrap().0==1
        }
    "#,
    );
}

#[test]
fn large_map_histories_and_composite_order_keep_conservative_positions() {
    let keys = (0..17)
        .map(|k| format!("{k}i32"))
        .collect::<Vec<_>>()
        .join(",");
    let e = proof_error(&format!(
        r#"
        #[contract]pub fn run()->i32 ensures{{result==15}}{{
            let keys=alloc::collections::BTreeSet::from([{keys}]);
            *keys.first().unwrap()
        }}
    "#
    ));
    assert!(e.contains("result"), "{e}");
    model(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run()->bool ensures{result}{
            let xs=BTreeSet::from([([1u32,2],false)]);
            let key=xs.first().unwrap();
            xs.contains(key)
        }
    "#,
    );
}

#[test]
fn empty_and_explicit_collections_are_checked_before_callback_invocation() {
    model(
        r#"
        use alloc::collections::{BTreeSet,BTreeMap};
        #[contract]pub fn run()->bool ensures{result}{
            let mut s=BTreeSet::<u32>::default();
            let mut m=BTreeMap::<u32,u32>::from([]);
            #[bounded(0)] for (_,_) in &mut m {}
            let none=#[bounded(0)] s.extract_if(..,|_|true).collect::<BTreeSet<u32>>();
            let items=#[bounded(0)] m.extract_if(..,|_,_|false).collect::<alloc::vec::Vec<_>>();
            let mut id=0u32;
            #[bounded(0)] for (key,_) in &mut m {id+=*key;}
            none.is_empty() && items.is_empty() && id==0
        }
    "#,
    );
}

#[test]
fn tiny_array_inputs_bound_plain_ordered_loops_and_set_merges() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let mut stock=BTreeMap::from([(1u32,3u32),(2,5),(2,9)]);
            for (&id,count) in stock.iter_mut(){*count+=id;}
            for (_,count) in stock.range_mut(2..){*count+=1;}
            for count in stock.values_mut(){*count*=2;}
            let mut sent=0u32;
            for (_, &amount) in stock.range(..2){sent+=amount;}
            let current=BTreeSet::from([1u32,4]);
            let next=BTreeSet::from([4u32,5]);
            let mut all=0u32;
            for &id in current.union(&next){all=all*10+id;}
            let remove=current.difference(&next).count();
            let shared=current.intersection(&next).count();
            let flips=current.symmetric_difference(&next).count();
            stock[&2]==24 && sent==8 && all==145 && remove==1 && shared==1 && flips==2
        }
    "#,
    );
    let wrong = proof_error(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run()->u32 ensures{result==4}{
            let a=BTreeSet::from([1u32,2]);
            let b=BTreeSet::from([3u32,4]);
            #[bounded(3)]
            a.union(&b).count() as u32
        }
    "#,
    );
    assert!(wrong.contains("run"), "{wrong}");
}

#[test]
fn unknown_or_mutable_key_domains_still_need_a_proof_bound() {
    for changes in [
        "m.insert(2,3);",
        "m=BTreeMap::from([(2u32,4u32),(3,6)]);",
        "let r=&mut m;r.insert(3,7);",
        "assert!(m.len()==1);",
        "if flag{m.insert(2,1);}",
        "m.get(&{assert!(m.contains_key(&1));1});",
        "for _ in 0u32..2{m.insert(4,1);}",
    ] {
        let source = crate::contract(&format!(
            "use alloc::collections::BTreeMap;
            #[contract]pub fn run(flag:bool)->u32 ensures{{result<=42}}{{
                let mut m=BTreeMap::from([(1u32,1u32)]);
                {changes}
                let mut sum=0u32;
                for (&key,_) in m.iter(){{sum+=key;}}
                sum
            }}"
        ));
        let err = crate::compile(&source, true)
            .err()
            .expect("no static key bound");
        assert!(err.contains("finite loop bound"), "{changes}: {err}");
        crate::compile_unverified(&source).unwrap();
    }
}

#[test]
fn map_endpoint_and_lookup_pairs_preserve_reference_depth_when_rebound() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let index=BTreeMap::from([(9u32,8u32),(2,3)]);
            let first=index.first_key_value().expect("first");
            let (k,v)=index.last_key_value().unwrap();
            let (&query,&amount)=index.get_key_value(&2).unwrap();
            *first.0==2 && *first.1==3 && *k==9 && *v==8 && query==2 && amount==3
        }
    "#,
    );
    let bad = diagnostic(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run(){
            let mut map=BTreeMap::from([(1u32,3u32)]);
            map.entry(1).and_modify().or_insert(4);
        }
    "#,
    );
    assert!(bad.contains("and_modify expects 1"), "{bad}");
}

#[test]
fn typed_map_hints_are_propagated_to_constructors_and_collect() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let mut m:BTreeMap<i32,u32>=BTreeMap::new();
            let keys:BTreeSet<i32>=BTreeSet::from([3,-1]);
            m.insert(-1,2);
            let entries:BTreeMap<i32,u32>=[(3i32,9u32),(-1,2),(3,7)].into_iter().collect();
            let found=entries.first_key_value();
            let pair=found.unwrap();
            let entry=*m.entry(4).or_insert_with_key(|key|key.unsigned_abs());
            keys.contains(&-1) && pair.0==-1 && pair.1==2 && entries[&3]==7 && entry==4
        }
    "#,
    );
}

#[test]
fn tree_methods_require_the_correct_receiver_arity_and_borrow_kind() {
    for (fragment, message) in [
        ("m.insert(4);", "expects"),
        ("m.entry(2).or_insert();", "expects"),
        ("m.first_entry().expect().get();", "expects"),
        ("m.is_disjoint(&m);", "is_disjoint"),
        ("a.is_subset(&a);", "is_subset"),
        ("a.first_entry().is_some();", "first_entry"),
        ("s.last_entry().is_some();", "last_entry"),
        ("a.entry(1).or_insert(2);", "entry"),
        ("a.entry(1).and_modify::<u32>(|_|{});", "type arguments"),
        ("let v=m.entry(2).or_insert::<u32>(5);", "type arguments"),
        (
            "let mut items=[1u32,2];s.extend(items.iter_mut());",
            "owned or shared",
        ),
    ] {
        let err = diagnostic(&format!(
            r#"
            use alloc::collections::{{BTreeMap,BTreeSet}};
            #[contract]pub fn run(){{
                let mut m=BTreeMap::from([(1u32,3u32)]);
                let mut s=BTreeSet::from([1u32,2]);
                let mut a=[1u32,2];
                {fragment}
            }}
        "#
        ));
        assert!(err.contains(message), "{fragment}\n{err}");
    }
}

#[test]
fn ordered_iterator_extent_requires_a_named_owner_and_valid_arguments() {
    model(
        r#"
        use alloc::collections::{BTreeMap,BTreeSet};
        #[contract]pub fn run()->bool ensures{result}{
            let map=(||BTreeMap::from([(1u32,2u32)]))();
            let set=(||BTreeSet::from([3u32,4]))();
            map[&1]==2 && set.len()==2
        }
    "#,
    );
    let code = crate::contract(
        r#"
        use alloc::collections::BTreeSet;
        #[contract]pub fn run(x:u32)->u32{
            BTreeSet::from([x,2u32]).into_iter().sum::<u32>()
        }
    "#,
    );
    crate::compile_unverified(&code).unwrap();
    for expr in [
        "[1u32].into_iter().collect::<BTreeSet<u32,u32>>()",
        "[(1u32,2u32)].into_iter().collect::<BTreeMap<u32>>()",
    ] {
        let err=diagnostic(&format!("use alloc::collections::{{BTreeMap,BTreeSet}};#[contract]pub fn run(){{let values={expr};}}"));
        assert!(err.contains("ordered collection type expects"), "{err}");
    }
}

#[test]
fn malformed_ordered_type_aliases_and_constructors_have_the_same_arity_checks() {
    for declaration in [
        "type Fees=BTreeMap;",
        "type Fees=BTreeMap<u32>;",
        "type Fees=BTreeSet<u32,u32>;",
    ] {
        let body = format!("use alloc::collections::{{BTreeMap,BTreeSet}}; {declaration} #[contract]pub fn run(){{}}");
        let message = diagnostic(&body);
        assert!(
            message.contains("BTreeMap<K,V>"),
            "{declaration}: {message}"
        );
    }
    for ctor in ["BTreeMap::<u32>::new()", "BTreeSet::<u32,u32>::new()"] {
        let body = format!("use alloc::collections::{{BTreeMap,BTreeSet}}; #[contract]pub fn run(){{let item={ctor};}}");
        let message = diagnostic(&body);
        assert!(message.contains("BTreeMap<K,V>"), "{ctor}: {message}");
    }
}

#[test]
fn both_sequence_key_types_resolve_the_element_order_before_map_construction() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        use alloc::vec::Vec as Local;
        #[contract] pub fn run()->bool ensures{result}{
            let sdk=BTreeMap::<Vec<u32>,u32>::new();
            let local=BTreeMap::<Local<u32>,u32>::new();
            sdk.is_empty() && local.is_empty()
        }
    "#,
    );
    for key in ["Vec<Val>", "alloc::vec::Vec<Val>"] {
        let body = format!("use alloc::collections::BTreeSet; #[contract]pub fn run(){{let ids=BTreeSet::<{key}>::new();}}");
        let message = diagnostic(&body);
        assert!(message.contains("Rust Ord"), "{key}: {message}");
    }
}
