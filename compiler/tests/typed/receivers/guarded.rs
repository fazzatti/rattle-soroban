//! A named guard keeps the original mutable place across pattern matching.
use crate::{diagnostic, model};

#[test]
fn a_named_text_range_writes_through_to_the_original_bytes() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut bytes=[65u8,66,67];
            let text=core::str::from_utf8_mut(&mut bytes);
            if let Ok(s)=text{
                let pair=s.get_mut(..2);
                if let Some(v)=pair{v.make_ascii_lowercase();}
            }
            bytes[0]==97 && bytes[1]==98 && bytes[2]==67
        }
    "#,
    );
    let err = diagnostic(
        "#[contract]pub fn run(){let mut a=[1u32];let p=a.get_mut(0);a[0]=1;*p.unwrap()=4;}",
    );
    assert!(err.contains("borrowed"), "{err}");
}

#[test]
fn named_guards_preserve_the_verified_rust_guest() {
    use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
    let source = include_str!("../../parity/spans/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/spans/contract.rt"));
    model(
        source
            .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
            .unwrap(),
    );
    let module = compile_unverified(source).unwrap();
    assert_eq!(module.wasm, compile_unverified(reference).unwrap().wasm);
    let metadata = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(metadata.functions.len(), 3);
    assert_eq!(metadata.specification.len(), 3);
}

#[test]
fn a_named_element_is_evaluated_once_and_can_move_to_another_guard() {
    let body = r#"
        #[contract]pub fn run(i:u32)->bool ensures{result}{
            let mut data=[1u32,2];
            let mut calls=0u32;
            let chosen:Option<&mut u32>=data.get_mut({calls+=1; i as usize});
            let live=chosen.is_some();
            let saved=chosen;
            let value=match saved {
                Some(n)=>{*n=7; *n},
                None=>{data[0]=3;data[0]},
            };
            calls==1 && live==(i<2) && value==if live {7}else{3}
                && data[0]==if i==0 {7}else if i==1 {1}else{3}
                && data[1]==if i==1 {7}else{2}
        }
    "#;
    model(body);
    let wrong = crate::proof_error(&body.replace("calls==1", "calls==2"));
    assert!(wrong.contains("ensures"), "{wrong}");
}

#[test]
fn named_windows_preserve_nested_alias_chains_and_residuals() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[1u32,2,3,4];
            let part=&mut data[1..];
            let saved:Option<&mut [u32]>=part.get_mut(1..3);
            let Some(window)=saved else{return false;};
            window.reverse();
            let head=window.first_mut();
            let value=head.expect("nonempty");
            *value+=3;
            data[0]==1 && data[1]==2 && data[2]==7 && data[3]==3
        }
    "#,
    );
    model(
        r#"
        fn bump(index:u32)->Option<u32>{
            let mut row=[1u32,3,7];
            let pair:Option<(&mut [u32],&mut [u32])>=row.split_at_mut_checked(index as usize);
            let (left,right)=pair?;
            let cell=left.last_mut();
            let last=cell?;
            *last+=4;
            let head=right.first_mut();
            let next=head?;
            *next+=2;
            Some(row[0]*100+row[1]*10+row[2])
        }
        #[contract]pub fn run()->bool ensures{result}{
            bump(1)==Some(557u32) && bump(2)==Some(179u32) &&
                bump(0).is_none() && bump(3).is_none() && bump(4).is_none()
        }
    "#,
    );
}

#[test]
fn named_result_and_option_views_mutate_the_chosen_payload() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut a:Option<u32>=Some(3);
            let p:Option<&mut u32>=a.as_mut();
            let read=p.map(|n|{*n+=2;*n});
            let mut err:Result<u32,u32>=Err(9);
            let q:Result<&mut u32,&mut u32>=err.as_mut();
            let saved=q.is_err();
            let e=q.unwrap_err();
            *e=7;
            let mut b:Result<u32,u32>=Ok(1);
            let r=b.as_mut();
            if let Ok(n)=r{*n+=2;}
            saved && read==Some(5u32) && a.unwrap()==5 && err.unwrap_err()==7 && b.unwrap()==3
        }
    "#,
    );
}

#[test]
fn a_named_split_writes_both_pieces_and_keeps_their_endpoints() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[1u32,2,3,4];
            let pair=data.split_at_mut_checked(2);
            let (a,b)=pair.expect("inside");
            a[0]=7;
            b[1]=a[0]+1;
            let other=data.split_last_mut();
            let final_word=other.map(|(n,rest)|{rest[1]=*n; *n+=1;*n});
            let chunk=data.first_chunk_mut::<2>();
            if let Some(prefix)=chunk { prefix.reverse(); }
            final_word==Some(9u32) && data[0]==8 && data[1]==7 && data[3]==9
        }
    "#,
    );
}

#[test]
fn named_disjoint_windows_keep_independent_aliases_and_owned_failures() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[1u32,2,3,4];
            let points:Result<[&mut u32;2],GetDisjointMutError>=data.get_disjoint_mut([1,3]);
            let [a,b]=points.unwrap();
            *a=6;
            *b=*a+2;
            let pieces:Result<[&mut [u32];2],_>=data.get_disjoint_mut([0..2,2..4]);
            let Ok([first,last])=pieces else{return false;};
            first.reverse();
            last[0]=first[1];
            let overlap=data.get_disjoint_mut([1,1]);
            let why=overlap.unwrap_err();
            let outside=data.get_disjoint_mut([2,8]);
            let absent=match outside {
                Err(GetDisjointMutError::IndexOutOfBounds)=>true,
                _=>false,
            };
            absent && why==GetDisjointMutError::OverlappingIndices &&
              data[0]==6 && data[1]==1 && data[2]==1 && data[3]==8
        }
    "#,
    );
}

#[test]
fn utf8_guard_errors_are_owned_and_never_write_to_the_source() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[97u8,255];
            let checked:Result<&mut str,core::str::Utf8Error>=str::from_utf8_mut(&mut data);
            let bad=match checked{
                Ok(s)=>{s.make_ascii_uppercase();false},
                Err(e)=>e.valid_up_to()==1 && data[0]==97,
            };
            let text:Result<&mut str,_>=str::from_utf8_mut(&mut data[..1]);
            let s=text.expect("ascii");
            let window:Option<&mut str>=s.get_mut(..);
            if let Some(v)=window{v.make_ascii_uppercase();}
            bad && data[0]==65 && data[1]==255
        }
    "#,
    );
}

#[test]
fn guarded_receivers_do_not_intercept_inherent_methods_or_shadowed_bindings() {
    model(
        r#"
        struct Item(u32);
        impl Item{fn get_mut(&self)->u32{self.0}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut data=[1u32,2];
            let x=Item(7);
            let n=x.get_mut();
            let a=data.first_mut();
            let a=a.is_some();
            data[0]=3;
            let unused:_=data.last_mut();
            data[1]=4;
            let [b,c]=data.first_chunk::<2>().copied().unwrap();
            a && b==3 && c==4 && n==7
        }
    "#,
    );
}

#[test]
fn guards_reject_aliasing_captures_escapes_and_mismatched_shapes() {
    for (input, expected) in [
        (
            "let p=a.get_mut(0); let other=a.get_mut(1); *p.unwrap()=1;",
            "borrowed",
        ),
        (
            "let p=a.get_mut(0);let yes=p.is_some();a[0]=1;*p.unwrap()=3;",
            "borrowed",
        ),
        (
            "let p=a.get_mut(0);let _=p.map_or({a[1]=1;0u32}, |v|*v);",
            "borrowed",
        ),
        ("let p=a.get_mut(0);*p.unwrap()={a[1]=1;3};", "borrowed"),
        (
            "let p=a.get_mut(0);*p.unwrap()=1;*p.unwrap()=2;",
            "already been consumed",
        ),
        ("let p=a.get_mut(0);let f=||p.unwrap();", "before capturing"),
        (
            "let p=a.get_mut(0);let x=Some(4u32).map(|v|{*p.unwrap()=v;v});",
            "loop or callback",
        ),
        (
            "let p=a.get_mut(0);let x=p.clone();",
            "before calling clone",
        ),
        ("let p=a.get_mut(0);let x=(p,);", "consume the guarded"),
        ("let mut p=a.get_mut(0);", "immutable name"),
        ("let p:Option<&u32>=a.get_mut(1);", "annotation"),
        ("let p:Option<u32>=a.get_mut(1);", "annotation"),
        ("let p:Option<&mut u64>=a.get_mut(1);", "annotation"),
        ("let p:Option<3>=a.get_mut(1);", "annotation"),
        ("let p:Option=a.get_mut(1);", "annotation"),
        ("let p:[u32;2]=a.get_mut(1);", "annotation"),
        (
            "let p:Result<&mut u32,3>=a.get_disjoint_mut([0,1]);",
            "annotation",
        ),
        (
            "let p:Result<&mut u32,u32>=a.get_disjoint_mut([0,1]);",
            "annotation",
        ),
        (
            "let p:Option<&mut u32>=a.get_disjoint_mut([0,1]);",
            "annotation",
        ),
        (
            "let p=a.get_mut(1);let (left,right)=p.unwrap();",
            "single name",
        ),
        (
            "let p=a.get_mut(1);let v=p.unwrap::<u32>();",
            "without type arguments",
        ),
        (
            "let p=a.split_first_mut();let v=p.unwrap();",
            "destructure guarded pieces",
        ),
        (
            "let p=a.get_disjoint_mut([0,1]);let [b,b]=p.unwrap();",
            "distinct names",
        ),
        ("let [b,c]=a.get_disjoint_mut([0,1]).expect(1);", "literal"),
        (
            "let [b,c]=a.get_disjoint_mut([0,1]).unwrap::<u32>();",
            "directly",
        ),
        (
            "let [result,c]=a.get_disjoint_mut([0,1]).unwrap();",
            "reserved local",
        ),
        (
            "let p=a.get_disjoint_mut([0,1]);if let Ok([x,y])|Ok([x,y])=p{}",
            "alternative mutable",
        ),
    ] {
        let err = diagnostic(&format!(
            "#[contract]pub fn run(){{let mut a=[1u32,2]; {input} }}"
        ));
        assert!(err.contains(expected), "{input}: {err}");
    }
}

#[test]
fn mutations_of_checked_out_receivers_return_to_the_exact_array_element() {
    let body = r#"
        struct Counter(u32);
        impl Counter { fn bump(&mut self) { self.0 += 1; } }
        fn advance(mut row:[Counter;2],i:u32)->Option<u32> {
            let pending=row.get_mut(i as usize);
            pending?.bump();
            Some(row[1].0)
        }
        #[contract]pub fn run()->bool ensures{result}{
            let mut row = [Counter(3), Counter(9)];
            let pending=row.get_mut(0);
            pending.unwrap().bump();
            let mut optional=Some(Counter(5));
            let live=optional.as_mut();
            live.expect("present").bump();
            row[0].0==4 && row[1].0==9 && optional.unwrap().0==6 &&
                advance(row,1)==Some(10u32)
        }
    "#;
    model(body);
    let error = crate::proof_error(&body.replace("row[0].0==4", "row[0].0==3"));
    assert!(error.contains("ensures"), "{error}");
}

#[test]
fn a_guarded_vector_or_option_receives_the_whole_update() {
    model(
        r#"
        extern crate alloc;
        use alloc::vec::Vec;
        #[contract]pub struct Vault;
        #[contractimpl]impl Vault {
            pub fn run()->bool ensures{result}{
                let mut pending=Some(Vec::<u32>::new());
                let action=pending.as_mut();
                action.unwrap().push(7);
                let mut entries=[Some(4u32),None];
                let entry=entries.get_mut(0);
                let previous=entry.unwrap().take();
                entries[0].is_none() && previous==Some(4u32) &&
                    pending.unwrap()[0]==7
            }
        }
    "#,
    );
}

#[test]
fn reborrowed_scalars_and_ignored_disjoint_results_release_the_original_loan() {
    model(
        r#"
        #[contract]pub fn run()->bool ensures{result}{
            let mut amount=3u32;
            let mut value=&mut amount;
            let other=&mut *value;
            *other=4;
            let mut data=[2u32,3];
            let pending=data.get_disjoint_mut([0,1]);
            let success=match pending {Ok(_)=>true,Err(_)=>false};
            data[0]=amount;
            data[0]==4 && success
        }
    "#,
    );
}

#[test]
fn the_result_error_projection_cannot_silently_drop_a_mutable_borrow() {
    let err=diagnostic("#[contract]pub fn run(){let mut v:Result<u32,u32>=Err(2);let pending=v.as_mut();let e=pending.err();}");
    assert!(err.contains("match the guarded error"), "{err}");
}

#[test]
fn private_methods_on_map_entry_projections_keep_the_original_key_and_owner() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        struct Counter(u32);
        impl Counter {fn bump(&mut self){self.0+=1;}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut m=BTreeMap::<u32,Counter>::new();
            let mut calls=0u32;
            m.entry({calls+=1;calls}).or_insert(Counter(1)).bump();
            m.get_mut(&1).unwrap().bump();
            m.entry(1).and_modify(|v|v.bump()).or_insert(Counter(0)).bump();
            m.first_entry().unwrap().into_mut().bump();
            m.get(&1).unwrap().0==6 && calls==1
        }
    "#,
    );
}

#[test]
fn entry_syntax_on_a_set_or_unrelated_adapter_cannot_manufacture_a_mutable_receiver() {
    for (value, message) in [
        ("s.entry(1).or_insert(2)", "entry"),
        ("s.bad_adapter().or_insert(2)", "bad_adapter"),
    ] {
        let err = diagnostic(&format!(
            r#"
            use alloc::collections::BTreeSet;
            struct Counter(u32);
            impl Counter {{fn bump(&mut self){{self.0+=1;}}}}
            #[contract]pub fn run(){{
                let mut s=BTreeSet::from([3u32]);
                {value}.bump();
            }}
        "#
        ));
        assert!(err.contains(message), "{value} returned {err}");
    }
}
