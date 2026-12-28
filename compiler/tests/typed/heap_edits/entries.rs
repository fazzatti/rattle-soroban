//! Entry typestate and PeekMut preserve key or root identity across edits.
use crate::{diagnostic, model};

#[test]
fn named_entry_binds_the_key_once_and_releases_its_loan() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run(amount:u32)->bool ensures{result}{
            let mut balances=BTreeMap::<u32,u32>::new();
            let mut n=0u32;
            let request=balances.entry({n+=1;n});
            n+=1;
            let owner=*request.key();
            let first=*request.or_insert(amount);
            let edited=balances.entry(owner).and_modify(|x| *x^=3);
            let current=edited.or_default();
            owner==1 && *current==(amount^3) && n==2 && first==amount
        }
    "#,
    );
}

#[test]
fn occupied_reborrows_and_removals_keep_writing_the_same_key() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run(id:u32,amount:u32)->bool ensures{result}{
            let mut bids=BTreeMap::<u32,u32>::new();
            let mut bid=bids.entry(id).insert_entry(amount);
            let key=*bid.key();
            let before=*bid.get();
            *bid.get_mut()^=7;
            let prior=bid.insert(amount.wrapping_add(1));
            let v=bid.get_mut();
            *v^=3;
            let removed=bid.remove_entry();
            key==id && before==amount && prior==(amount^7) && removed.0==id &&
                removed.1==(amount.wrapping_add(1)^3) && bids.is_empty()
        }
    "#,
    );
}

#[test]
fn match_consumes_one_saved_entry_and_checks_the_occupied_branch() {
    model(
        r#"
        use alloc::collections::{BTreeMap,btree_map::Entry};
        #[contract]pub fn run(id:u32, amount:u32)->bool ensures{result}{
            let mut ledger=BTreeMap::from([(1u32,5u32)]);
            let request=ledger.entry(id);
            let answer=match request {
                Entry::Occupied(v)=>{
                    let current=v.into_mut();
                    *current=amount;
                    *current
                }
                Entry::Vacant(v)=>{
                    let key=*v.key();
                    let value=v.insert(key);
                    *value=amount;
                    *value
                }
            };
            answer==amount && ledger[&id]==answer && ledger.len()==if id==1 {1}else{2}
        }
    "#,
    );
}

#[test]
fn vacant_insert_entry_and_consumed_keys_share_the_saved_key() {
    model(
        r#"
        use alloc::collections::btree_map::Entry::{Vacant as Empty,Occupied as Full};
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut ledger=BTreeMap::<u32,u32>::new();
            let answer=match ledger.entry(1){
                Full(v)=>v.remove(),
                Empty(v)=>{
                    let saved=v.insert_entry(8);
                    *saved.get()
                }
            };
            let old=match ledger.entry(1){Full(v)=>v.remove(),Empty(v)=>v.into_key()};
            let key=match ledger.entry(2){Full(v)=>v.remove(),Empty(v)=>v.into_key()};
            old==8 && answer==8 && ledger.is_empty() && key==2
        }
    "#,
    );
}

#[test]
fn pop_removes_the_original_guard_root_even_after_a_demotion() {
    model(
        r#"
        use alloc::collections::{binary_heap::PeekMut,BinaryHeap};
        #[contract]pub fn run()->bool ensures{result}{
            let mut offers=BinaryHeap::from([3u32,9,5,7,1]);
            let mut best=offers.peek_mut().unwrap();
            let initial=*best;
            *best=0;
            *best=1;
            let removed=PeekMut::pop(best);
            let next=PeekMut::pop(offers.peek_mut().unwrap());
            initial==9 && removed==1 && next==7 && offers.len()==3 && *offers.peek().unwrap()==5
        }
    "#,
    );
}

#[test]
fn disallow_detached_entry_or_reusing_consumed_handles() {
    for (body, expected) in [
        ("let e=m.entry(1);m.clear();let k=*e.key();", "borrowed"),
        (
            "let e=m.entry(1);let _=e.or_insert(0);let k=*e.key();",
            "consumed",
        ),
        ("let e=m.entry(1).insert_entry(7);e.insert(3);", "mutable"),
        (
            "let mut e=m.entry(1).insert_entry(7);let v=e.get_mut();e.insert(3);*v+=1;",
            "borrowed",
        ),
        ("let g=q.peek_mut().unwrap();*g=2;", "mutable"),
        (
            "let g=q.peek_mut().unwrap();let _=PeekMut::pop(g);let _=PeekMut::pop(g);",
            "consumed",
        ),
        ("let _=PeekMut::pop(2u32);", "active BinaryHeap guard"),
    ] {
        let source=format!("use alloc::collections::{{BTreeMap,BinaryHeap,binary_heap::PeekMut}};#[contract]pub fn run(){{let mut m=BTreeMap::from([(1u32,2u32)]);let mut q=BinaryHeap::from([2u32]);{body}}}");
        let msg = diagnostic(&source);
        assert!(msg.contains(expected), "{body}: {msg}");
    }
}

#[test]
fn endpoints_defer_key_access_on_empty_and_keep_the_occupied_loan_after_move() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contract]pub fn run()->bool ensures{result}{
            let mut prices=BTreeMap::from([(3i32,5u32),(-2,9)]);
            let first=prices.first_entry();
            let existed=first.is_some();
            let first=first;
            let low=match first{
                Some(mut v)=>{*v.get_mut()+=1;v.remove()},
                None=>0u32
            };
            let last=prices.last_entry();
            let mut saved=last.expect("one bid");
            let key=*saved.key();
            let prev=saved.insert(10);
            let (returned,current)=saved.remove_entry();
            let blank=prices.last_entry();
            let empty=blank.is_none();
            let none=match blank{Some(v)=>v.remove(),None=>77u32};
            let fallback=match prices.first_entry(){Some(_)=>false,None=>true};
            existed && low==10 && key==3 && prev==5 && returned==3 && current==10 &&
              empty && none==77 && fallback && prices.is_empty()
        }
    "#,
    );
}

#[test]
fn matches_handle_direct_chains_let_patterns_and_fresh_inference() {
    model(
        r#"
        use alloc::collections::{BTreeMap,btree_map::Entry as Bid};
        #[contract]pub fn run()->bool ensures{result}{
            let mut bids=BTreeMap::new();
            let edit=bids.entry(1i32).and_modify(|v|*v+=1);
            let edit=edit;
            let opening=*edit.or_insert(7u32);
            let applied=match bids.entry(1).and_modify(|v|*v+=1){
                Bid::Occupied(mut v)=>{let old=v.insert(9); old==8 && v.remove()==9 && bids.is_empty()}
                Bid::Vacant(_)=>false
            };
            if let Bid::Vacant(v)=bids.entry(-2) {v.insert_entry(3);}
            if let Bid::Vacant(v)=bids.entry(5) {*v.insert_entry(4).into_mut()+=1;}
            if let Some(mut last)=bids.last_entry() { *last.get_mut()+=2; }
            let t=match bids.entry(8){Bid::Vacant(v)=>v.into_key()==8 && bids.len()==2,_=>false};
            opening==7 && applied && bids[&-2]==3 && bids[&5]==7 && t
        }
    "#,
    );
}

#[test]
fn both_credit_branches_preserve_the_actual_previous_value_for_any_delta() {
    for (id, expected) in [(1, 5), (2, 2)] {
        let src = r#"
          use alloc::collections::{BTreeMap,btree_map::Entry};
          #[contract]pub fn run(amount:u32)->bool ensures{result}{
            let mut ledger=BTreeMap::from([(1u32,5u32)]);
            let request=ledger.entry(SELECTEDu32);
            let answer=match request{
                Entry::Occupied(v)=>{
                    let current=v.into_mut();
                    *current^=amount;
                    *current
                }
                Entry::Vacant(v)=>{
                    let key=*v.key();
                    let value=v.insert(key);
                    *value^=amount;
                    *value
                }
            };
            answer==(EXPECTEDu32^amount) && ledger[&SELECTEDu32]==answer
          }
        "#
        .replace("SELECTED", &id.to_string())
        .replace("EXPECTED", &expected.to_string());
        model(&src);
    }
}

#[test]
fn invalid_entry_patterns_and_endpoints_are_diagnosed_before_emission() {
    for (fragment, expected) in [
        ("let e=m.entry(1);let out=(e,1u32);", "cannot escape"),
        (
            "let e=m.first_entry();m.clear();let _=e.unwrap().remove();",
            "borrowed",
        ),
        (
            "let e=m.first_entry();let n=e.unwrap().remove();let b=e.is_none();",
            "consumed",
        ),
        (
            "let e=m.entry(1);for _i in 0u32..2 { e.or_default(); }",
            "captured",
        ),
        ("match m.entry(1) { Some(v)=>{},_=>{} }", "Occupied"),
        (
            "match m.entry(1) { Entry::Vacant(ref v)=>{},_=>{} }",
            "single name",
        ),
        (
            "match m.entry(1) { Entry::Occupied(v)|Entry::Vacant(v)=>{} }",
            "single name",
        ),
        ("match m.entry(1) { Entry::Occupied=>{},_=>{} }", "Occupied"),
        (
            "match m.last_entry() { Entry::Occupied(v)=>{},_=>{} }",
            "endpoint",
        ),
        (
            "let mut b=BTreeMap::new();match b.entry(1){ Entry::Vacant(v)=>{},_=>{} }",
            "concrete",
        ),
    ] {
        let src=format!("use alloc::collections::{{BTreeMap,btree_map::Entry}};#[contract]pub fn run(){{let mut m=BTreeMap::from([(1u32,2u32)]);{fragment}}}");
        let msg = diagnostic(&src);
        assert!(msg.contains(expected), "{fragment}: {msg}");
    }
}

#[test]
fn peek_mut_pop_under_a_pattern_consumes_its_guard() {
    model(
        r#"
        use alloc::collections::{binary_heap::PeekMut as Head,BinaryHeap};
        #[contract]pub fn run()->bool ensures{result}{
            let mut q=BinaryHeap::from([8i32,3]);
            let first=if let Some(mut g)=q.peek_mut(){ *g=-5; Head::pop(g) }else{0i32};
            let next=q.peek_mut();
            let last=Head::pop(next.expect("one left"));
            first==-5 && last==3 && q.is_empty()
        }
    "#,
    );
    for (frag, needle) in [
        (
            "let best=q.peek_mut().unwrap();for _n in 0u32..2 { PeekMut::pop(best); }",
            "original loop",
        ),
        (
            "let top=q.peek_mut().unwrap(); let r=PeekMut::pop(top);let k=*top;",
            "consumed",
        ),
        (
            "let b=q.peek_mut().unwrap();let k=PeekMut::pop(b,b);",
            "expects",
        ),
    ] {
        let src=format!("use alloc::collections::{{BinaryHeap,binary_heap::PeekMut}};#[contract]pub fn run(){{let mut q=BinaryHeap::from([2u32]);{frag}}}");
        let msg = diagnostic(&src);
        assert!(msg.contains(needle), "{frag}: {msg}");
    }
}

#[test]
fn a_guarded_wildcard_does_not_consume_a_missing_key_or_an_empty_endpoint() {
    model(
        r#"
        use alloc::collections::{BTreeMap,btree_map::Entry};
        #[contract] pub fn run(skip:bool)->bool ensures{result}{
            let mut bids=BTreeMap::<u32,u32>::new();
            let credit=match bids.entry(2) {
                _ if skip => 0u32,
                Entry::Vacant(v) => v.insert(7).wrapping_add(1u32),
                Entry::Occupied(v) => v.remove()
            };
            let redeemed=match bids.last_entry() {
                Option::None=>0u32,
                Option::Some(v)=>v.remove()
            };
            bids.is_empty() && if skip { credit==0 && redeemed==0 } else { credit==8 && redeemed==7 }
        }
    "#,
    );
}
