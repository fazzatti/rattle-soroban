//! Paths through and around the short array-count lowering.
use crate::{diagnostic, model, proof_error};

#[test]
fn scalar_count_preserves_nonzero_elements_and_both_integer_signs() {
    let code = r#"
        use core::num::NonZeroU32;
        #[contract] pub fn rank(n:u32)->u32
            ensures{result==if n<=1{3}else{2}} {
            let key=NonZeroU32::new(1).unwrap();
            let next=NonZeroU32::new(n).unwrap_or(key);
            let row=[key,next,key];
            row.iter().filter(|&&v|v==key).count() as u32
        }"#;
    model(code);
    assert!(proof_error(&code.replace("n<=1", "n==0")).contains("rank"));
    model(
        r#"
        #[contract]pub fn count()->bool ensures{result} {
            let key=-1i64;
            let row=[-5i64,key,2i64];
            row.iter().filter(|&&v|v<key).count()==1
        }"#,
    );
}

#[test]
fn side_effects_nested_patterns_and_aliases_use_the_general_walk() {
    model(
        r#"
        #[contract] pub fn count()->bool ensures{result} {
            let row=[1u32,2,3];
            let mut visits=0u32;
            let mut key=1u32;
            let alias=&mut key;
            let small=row.iter().filter(|&&v|v<=*alias).count();
            let all=row.iter().filter(|&&v|{visits+=1;v>0}).count();
            let rest=row.iter().filter(|&&v|v>key+1).count();
            let yes=row.iter().filter(|&&v|v==v).count();
            let backwards=row.iter().filter(|&&v|key<v).count();
            let pairs=[(1u32,2u32),(3,2)];
            let a=pairs.iter().filter(|&&(x,y)|x<y).count();
            let one=Some(1u32);
            let bits=[false,true,true];
            let truth=true;
            let k=bits.iter().filter(|&&v|v&truth).count();
            visits==3 && small==1 && all==3 && rest==1 && yes==3 && backwards==2 && a==1
                && one.iter().filter(|&&v|v==key).count()==1 && k==2
        }"#,
    );
}

#[test]
fn an_explicitly_short_scan_bound_cannot_be_removed_by_counting() {
    assert!(diagnostic(
        "#[contract] pub fn run()->u32{ #[bounded(2)] return (0..3).count() as u32; }"
    )
    .contains("returned iterator"));
    model(
        r#"
        #[contract] pub fn count(n:u32)->u32
          traps_if{n>0} ensures{result==0} {
            if n>0 {
                let key=1u32;
                let row=[n,2,3];
                let k=#[bounded(2)] row.iter().filter(|&&v|v>key).count();
                return k as u32;
            }
            0
        }"#,
    );
}

#[test]
fn explicit_unit_and_indirect_defaults_stay_local() {
    model(
        r#"
        extern crate alloc;
        use alloc::boxed::Box;
        #[derive(Default)]
        struct Slot { value: Box<u32> }
        #[contract]pub fn count()->bool ensures{result}{
            let state=Slot::default();
            *state.value==0
        }"#,
    );
}

#[test]
fn invalid_slice_endpoints_and_named_fields_are_reported() {
    for (body, needle) in [
        ("let mut a=[1u32,4];let _=a.front_mut();", "front_mut"),
        (
            "let mut a=[1u32,4];let _=a.select_nth_unstable(0).middle;",
            "selection",
        ),
        (
            "let mut a=[1u32,4];let _=a.select_nth_unstable(0).3;",
            "selection",
        ),
    ] {
        let error = diagnostic(&format!("#[contract]pub fn bad(){{{body}}}"));
        assert!(error.contains(needle), "{body} {error}");
    }
}

#[test]
fn eager_assignments_run_the_rhs_once_while_logical_operators_short_circuit() {
    let src = r#"#[contract]pub fn policy(a:bool,b:bool)->bool ensures{result}{
        let mut both=a;
        let mut either=a;
        let mut n=0u32;
        both &= {n+=1;b};
        either |= {n+=1;b};
        let _=false && {n+=1;a};
        let _=true || {n+=1;b};
        n==2 && both==(a&&b) && either==(a||b)
    }"#;
    model(src);
    assert!(proof_error(&src.replace("n==2", "n==1")).contains("policy"));
    model(
        r#"#[contract]pub fn ratio(n:u32)->bool traps_if{n==0} ensures{!result}{
        false & (1u32/n>0)
    }"#,
    );
}

#[test]
fn expanding_maps_support_folds_filters_and_input_length_uncertainty() {
    model(
        r#"#[contract]pub fn run()->bool ensures{result}{
        let n='ß'.to_uppercase().fold(0u32,|acc,c|acc+c as u32);
        let hex='A'.escape_unicode().filter(|&c|c=='4').count();
        let words=[65u16,0,66];
        let count=char::decode_utf16(words.into_iter().filter(|&v|v!=0)).count();
        n==166 && count==2 && hex==1 && 'ß'.to_uppercase().count()==2
    }"#,
    );
}

#[test]
fn typed_scratch_inference_and_error_kinds_are_local_values() {
    model(
        r#"use core::mem::MaybeUninit;
        use core::num::IntErrorKind;
        #[contract]pub fn run()->bool ensures{result}{
            let mut slot:MaybeUninit<_>=MaybeUninit::<u32>::uninit();
            let n=slot.write(7);
            let error=IntErrorKind::InvalidDigit;
            *n==7 && *"B".parse::<u8>().unwrap_err().kind()==error
        }"#,
    );
    let mutable = diagnostic(
        r#"#[contract]pub fn bad()->u32
        ensures { str::from_utf8_mut(&mut [65u8]).is_ok() }{1}"#,
    );
    assert!(mutable.contains("contract body"), "{mutable}");
    let bad =
        diagnostic(r#"#[contract]pub fn bad()->u32{"a b".split_whitespace(' ').count() as u32}"#);
    assert!(bad.contains("split_whitespace"), "{bad}");
}

#[test]
fn derived_defaults_follow_late_declarations_and_pack_fields_in_wire_order() {
    model(
        r#"
        extern crate alloc;
        use alloc::boxed::Box;
        use alloc::string::String;
        #[derive(Default)]
        struct Shipment { label:Label, status:Status, cost:Box<Fee<u32>>, meta:(u32,bool) }
        #[derive(Default)] struct Label { code:[u8;3], check:char, name:String }
        #[derive(Default)] enum Status { #[default] Pending, Paid }
        #[derive(Default)] struct Fee<T> { units:T }
        #[contract] pub fn fresh()->bool ensures{result}{
            let s=Shipment::default();
            s.label.code[1]==0 && s.label.check=='\0' && s.label.name.is_empty() &&
            s.meta.0==0 && !s.meta.1 && s.cost.units==0 && matches!(s.status,Status::Pending)
        }
    "#,
    );
    for (definition, why) in [
        ("struct TooWide { a:[u32;33] }", "up to 32"),
        (
            "struct Missing { a:NoDefault }struct NoDefault { n:u32 }",
            "no derived default",
        ),
        ("struct Full { a:[[[u32;32];32];32] }", "large default"),
    ] {
        let msg = diagnostic(&format!(
            "#[derive(Default)]{definition} #[contract]pub fn check(){{}}"
        ));
        assert!(msg.contains(why), "{definition} {msg}");
    }
}

#[test]
fn opportunities_for_count_fusion_keep_real_aliases_and_projections_intact() {
    model(
        r#"
    #[contract]pub fn count()->bool ensures{result}{
        let mut xs=[9u32,7,4];
        let limit=5u32;
        let other=&mut xs;
        let a=other.iter().filter(|&&n|n>limit).count();
        let b=other.iter().copied().count();
        let c=other.iter().filter(|&&n|n<=limit).count();
        a==2 && b==3 && c==1
    }"#,
    );
}

#[test]
fn a_guard_can_be_read_through_an_option_residual_in_the_final_expression() {
    model(
        r#"#[contract]pub fn first(n:u32)->Option<u32>
       ensures{result.is_some()==(n<2)}{
        let mut bins=[4u32,3];
        let place=bins.get_mut(n as usize);
        Some(*place?)
    }"#,
    );
    model(
        r#"#[contract]pub fn set()->bool ensures {result}{
        let mut values=[2u32,3];
        match values.get_disjoint_mut([0,1]) {
            Ok([a,b])=>{*a+=*b;},
            Err(_)=>{}
        }
        values[0]==5
    }"#,
    );
}

#[test]
fn service_handles_are_not_rust_pointers() {
    let bad =
        diagnostic("#[contract]pub fn bad(env:Env){let storage=env.storage();let _=*storage;}");
    assert!(bad.contains("unsupported unary operator"), "{bad}");
}
#[test]
fn local_owners_keep_their_types_through_generic_specialization() {
    model(
        r#"
    extern crate alloc;
    use alloc::collections::{BinaryHeap,LinkedList,BTreeSet,BTreeMap,VecDeque};
    use alloc::vec::Vec;
    use alloc::string::String;
    fn relay<T>(value:T)->T{value}
    #[contract]pub fn own()->bool ensures{result}{
        let data=relay(Vec::from([2u32,3]));
        let deque=relay(VecDeque::from([2u32]));
        let list=relay(LinkedList::from([3u32]));
        let heap=relay(BinaryHeap::from([2u32,3]));
        let set=relay(BTreeSet::from([1u32,3]));
        let tree=relay(BTreeMap::from([(1u32,8u32)]));
        let text=relay(String::from("ok"));
        data.len()==2 && *deque.front().unwrap()==2 && *list.front().unwrap()==3 &&
        *heap.peek().unwrap()==3 && set.contains(&1u32) && *tree.get(&1u32).unwrap()==8 &&
        text.len()==2
    }"#,
    );
}

#[test]
fn a_scalar_byte_view_has_a_fixed_length_and_a_checked_read() {
    model(
        r#"
    use soroban_sdk::crypto::bn254::Bn254Fr;
    #[contract]pub fn in_view(x:Bn254Fr,n:u32)->bool ensures{result==(n<32)} {
        let bytes=x.to_bytes();
        let first=bytes.get(0).unwrap();
        let check=bytes.get(0).unwrap();
        bytes.len()==32 && first==check && bytes.get(n).is_some()
    }"#,
    );
}

#[test]
fn local_validation_paths_used_by_batch_contracts_do_not_change_payloads() {
    model(
        r#"
    #[contract]pub fn batch()->bool ensures{result}{
        let mut bins=[8u32,6,5];
        let parses:Option<u32>="9".parse().ok();
        let max:u32=1.max(3);
        let b=6u32;
        let keep=|&&n|n>b;
        let cap=bins.iter().filter(keep).count();
        let eligible=bins.iter().filter(|&&v|v>=b).count();
        let different=bins.iter().filter(|&&v|v!=b).count();
        let ok=match bins.get_disjoint_mut([1,2]){
            Ok(_)=>true,
            _=>false,
        };
        ok && parses==Some(9u32) && max==3 && cap==1 && eligible==2 && different==2
    }"#,
    );
}
#[test]
fn invalid_batch_item_usage_is_diagnosed_before_emission() {
    for (body, why) in [
        (
            "let mut a=[1u32];let _=a.front_mut().unwrap();",
            "front_mut",
        ),
        (
            "let mut a=[1u32];let g=a.back_mut();let _=g.is_some();",
            "back_mut",
        ),
        (
            "let mut q=(0u32..3).peekable();let _=q.next_if_map::<u32>(|v|unknown(v));",
            "unknown",
        ),
        (
            "let mut q=(0u32..3).peekable();let _=q.next_if_map_mut::<u32>(|v|Some(*v+absent));",
            "absent",
        ),
        (
            "let mut r=true..false;let _=r.next();",
            "primitive endpoints",
        ),
        ("let r:core::other::Range<u32>=0..3;", "range type"),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn bad(){{{body}}}"));
        assert!(msg.contains(why), "{body} {msg}");
    }
}
