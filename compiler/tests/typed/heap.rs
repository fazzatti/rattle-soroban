use crate::{diagnostic, model, proof_error};

#[test]
fn empty_buffers_infer_their_element_from_a_loop_or_an_insert() {
    model(
        r#"extern crate alloc;
    #[contract] pub fn run()->u32 ensures { result==6 } {
        let mut values = alloc::vec![];
        (0u32..4).for_each(|n|values.push(n));
        let mut total=0u32;
        #[bounded(4)]
        for i in values {total+=i;}
        total
    }"#,
    );
    model(
        r#"use alloc::vec::Vec as List;
    #[contract] pub fn run()->u32 ensures { result==10 } {
        let mut values = List::default();
        values.insert(0,7u32);
        let mut empty=List::new();
        empty.extend(1u32..3);
        values.append(&mut empty);
        assert!(empty.is_empty());
        values[0]+values[1]+values.pop().unwrap()
    }"#,
    );
}

#[test]
fn removal_returns_the_previous_value_and_moves_only_the_selected_tail() {
    model(
        r#"use alloc::vec;
    #[contract] pub fn run()->u32 ensures { result==174 } {
        let mut a=vec![1u32,2,3,7];
        let mut b=a.clone();
        let first=a.swap_remove(0);
        let _=b.remove(0);
        let tail=a.split_off(1);
        assert!(tail.len()==2 && b[0]==2 && a.len()==1);
        a.truncate(5);
        b.clear();
        assert!(b.pop().is_none());
        first*100+a[0]*10+tail[0]*2
    }"#,
    );
}

#[test]
fn owned_byte_sequences_reuse_byte_storage_and_keep_their_element_width() {
    model(
        r#"extern crate alloc;
    use alloc::vec::Vec as Buffer;
    #[contract] pub fn run()->u32 ensures { result==252 } {
        let mut a: Buffer<u8>=alloc::vec![254;2];
        let mut b=Buffer::<u8>::from([0,255]);
        let x=b.remove(1);
        a.extend_from_slice(&b[..]);
        b.insert(1,x);
        a[0]=b[1].wrapping_add(253);
        let cp=a.as_slice().to_vec();
        cp[0] as u32
    }"#,
    );
}

#[test]
fn collection_uses_only_the_yielded_items_and_obeys_the_inspection_bound() {
    model(
        r#"use alloc::vec::Vec;
    #[contract] pub fn run()->u32 ensures { result==14 } {
        let mut a:Vec<u32>=(1u32..6).filter(|n|*n%2==0).collect();
        let mut b=(1u32..4).map(|n|n+1).collect::<Vec<_>>();
        a.extend([1u32,3].iter());
        b.truncate(2);
        a.pop().unwrap()+a[0]+a[1]+b[0]+b[1]
    }"#,
    );
    model(
        r#"use alloc::vec::Vec;
    #[contract] pub fn run()->u32 ensures { result==2 } {
        let a:Vec<u32>=(1u32..3).collect::<_>();
        let mut b=Vec::from([1u32,3]);
        b.extend_from_slice(&a);
        b.pop().unwrap()
    }"#,
    );
    let err = proof_error(
        r#"#[contract] pub fn run()->u32 ensures {result==3} {
        let v=(1u32..3).collect::<alloc::vec::Vec<u32>>();
        v.len() as u32
    }"#,
    );
    assert!(err.contains("result"), "{err}");
}

#[test]
fn a_growable_local_never_silently_becomes_an_sdk_value() {
    for (body, why) in [
        ("let a=alloc::vec![];", "element type"),
        (
            "let a=alloc::vec::Vec::<u32>::with_capacity(5,6);",
            "constructor",
        ),
        ("let a=alloc::vec::Vec::<u32,bool>::new();", "exactly one"),
        ("let a:alloc::vec::Vec=alloc::vec![1u32];", "exactly one"),
        (
            "let a=alloc::vec::Vec::<u32>::from(7u32);",
            "array or slice",
        ),
        (
            "let x=[true]; let a=alloc::vec::Vec::<u32>::from(x);",
            "element type",
        ),
        (
            "let mut a=alloc::vec![1u32]; a.append(&mut a);",
            "distinct source",
        ),
        ("let a=alloc::vec![2u32]; a.push(3u32);", "mutable local"),
        ("let mut a=alloc::vec![1u32]; a.insert(false,3u32);", "U32"),
        ("let mut a=alloc::vec![2u32]; a.extend(1i32..3);", "HeapVec"),
        (
            "let mut x=[1u32,2]; let mut v=alloc::vec![2u32];v.extend(x.iter_mut());",
            "owned or shared",
        ),
        ("let a=(1u32..4).collect();", "collect into"),
        (
            "let a=(1u32..4).collect::<alloc::vec::Vec<i32>>();",
            "collect into",
        ),
        ("let a=(1u32..4).collect::<u32>();", "collect into"),
        (
            "let a=[1u32,2].iter().collect::<alloc::vec::Vec<_>>();",
            "copied",
        ),
        ("let mut a=alloc::vec![2u32]; a.push(true);", "U32"),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn run(){{ {body} }}"));
        assert!(msg.contains(why), "{body}: {msg}");
    }
    let err = diagnostic("#[contract]pub fn run(xs:alloc::vec::Vec<u32>)->u32{xs.len() as u32}");
    assert!(err.contains("is local"), "{err}");
}

#[test]
fn a_single_consumer_forwards_ranges_but_observable_vectors_keep_their_contents() {
    model(
        r#"use alloc::vec::Vec;
    #[contract]pub fn run()->u32 ensures {result==14} {
        let mut input=Vec::new();
        input.extend(2u32..5);
        let n=input.len() as u32;
        input.push(2u32);
        let mut sum=n;
        #[bounded(4)]
        for i in input {sum+=i;}
        sum
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==84} {
        let mut limit=5u32;
        let mut words=alloc::vec::Vec::<u32>::new();
        (2u32..limit).for_each(|i|words.push(i));
        limit=9;
        let mut total=0u32;
        #[bounded(3)]
        for i in words {total+=i;}
        total*9+limit-6
    }"#,
    );
    model(
        r#"#[contract]pub fn run()->u32 ensures {result==6} {
        let mut numbers=alloc::vec![3u32];
        numbers.extend(1u32..3);
        let mut sum=0u32;
        #[bounded(3)]
        for n in numbers {sum+=n;}
        sum
    }"#,
    );
    model(
        r#"#[contract]pub fn run() reads {} {
        let mut numbers=alloc::vec![];
        numbers.extend(0u32..3);
        for n in numbers {assert!(n<3);}
    }"#,
    );
    for (body,why) in [
        ("let mut words=alloc::vec::Vec::<i32>::new(); words.extend(0u32..2); for _ in words {}","element type differ"),
        ("let words=alloc::vec::Vec::<u32>::new(); (0u32..1).for_each(|x|words.push(x)); for _ in words {}","mutable local"),
    ]{
        let msg=diagnostic(&format!("#[contract]pub fn run(){{ {body} }}"));
        assert!(msg.contains(why),"{msg}");
    }
}

#[test]
fn a_nonempty_precondition_still_gets_a_complete_reachability_check() {
    model(
        r#"#[contract]pub fn run(a:Vec<i32>)->u32
           requires{a.len()==2} ensures{result==2}{a.len()}"#,
    );
    let msg = proof_error(
        r#"#[contract]pub fn run(a:Vec<i32>)->u32
           requires{a.len()==2} ensures{result<2}{a.len()}"#,
    );
    assert!(msg.contains("result"), "{msg}");
}

#[test]
fn invalid_local_vector_expressions_produce_diagnostics() {
    for (src, reason) in [
        ("let x=alloc::vec![0u32;];", "expression"),
        ("let x=alloc::vec::Vec::<5>::new();", "element type"),
        ("let x:alloc::vec::Vec<3>=alloc::vec![];", "element type"),
        (
            "let mut x=alloc::vec![0u32];x.pop(1);",
            "invalid array mutation",
        ),
        ("let mut x=1u32;x.extend(0u32..4);", "extend on U32"),
        (
            "let mut a=alloc::vec![1u32];(&mut a).extend(1u32..2);a.push();",
            "invalid array mutation",
        ),
    ] {
        let msg = diagnostic(&format!("#[contract]pub fn run(){{ {src} }}"));
        assert!(msg.contains(reason), "{src}: {msg}");
    }
}

#[test]
fn range_forwarding_preserves_nonidentity_producers_and_shared_consumers() {
    for producer in [
        "(0u32..3).for_each(|x|{a.push(x);});",
        "(0u32..3).for_each(|x|a.push(x+1));",
        "(0u32..3).for_each(|x| -> () {a.push(x);});",
        "(&mut a).extend(0u32..3);",
    ] {
        let sum = if producer.contains("x+1") { 6 } else { 3 };
        model(&format!(
            r#"#[contract]pub fn run()->u32 ensures{{result=={sum}}}{{
            let mut a=alloc::vec::Vec::<u32>::new();
            {producer}
            let mut sum=0u32;
            #[bounded(3)]
            for n in a {{sum+=n;}}
            sum
        }}"#
        ));
    }
    model(
        r#"#[contract]pub fn run()->u32 ensures{result==9}{
        let mut a=alloc::vec::Vec::<u32>::new();
        a.extend(2u32..5);
        let mut sum=0u32;
        #[bounded(3)]
        for n in &a {sum+=*n;}
        sum
    }"#,
    );
}

#[test]
fn vectors_and_shared_windows_keep_their_local_shapes_in_an_array() {
    model(
        r#"/// Owned working rows
    extern crate alloc;
    #[contract] pub fn run()->u32 ensures {result==8}{
        let row=[4u32,6];
        let owned=[alloc::vec![3u32],alloc::vec![2u32]];
        let parts=[&row[..],&row[0..2]];
        owned[1][0]+parts[0][1]
    }"#,
    );
}
