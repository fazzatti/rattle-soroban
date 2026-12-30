//! Local allocation handles preserve ownership without exposing Wasm memory.
use crate::{diagnostic, model, proof_error};

#[test]
fn reborrowed_boxes_and_relocated_closure_frames_keep_distinct_owners() {
    model(
        r#"
        use alloc::boxed::Box;
        fn read<F:Fn()->u32>(f:F)->u32{f()}
        fn add(v:&mut u32){*v+=1;}
        #[contract]pub fn run()->bool ensures{result}{
            let mut p=Box::new(1u32);
            add(&mut *p.as_mut());
            let mut current=0u32;
            let mut step=move ||{current+=1;current};
            let mut worker=move ||step()+step();
            let mut copy=worker;
            let first=copy();
            let direct=worker();
            let mut scalar=5u32;
            (|n:&mut u32| *n+=1)(&mut scalar);
            let view=&mut scalar;
            let get=||*view;
            let also=get;
            first==3 && direct==3 && copy()==7 && *p==2 && read(also)==6
        }
    "#,
    );
}

#[test]
fn one_shot_option_callbacks_accept_generic_functions_and_borrowed_inputs() {
    model(
        r#"
        fn map_once(x:u32, f:impl FnOnce(u32)->u32)->u32{Some(x).map(f).unwrap()}
        fn id<T>(x:T)->T{x}
        fn classify<T,U>(x:T, f:impl Fn(&T)->U)->U{f(&x)}
        #[contract]pub fn run()->bool ensures{result}{
            let unused=|n:u32|n+1;
            let a=Some(3u32).map(move|x|x+1).unwrap();
            let b=map_once(7,id);
            let ok=classify(9u32,|x|*x>2);
            ok && a==4 && b==7 && unused(1)==2
        }
    "#,
    );
}

#[test]
fn a_binary_heap_survives_generic_identity_but_a_concrete_alias_has_no_parameters() {
    model(
        r#"
        use alloc::collections::BinaryHeap;
        fn id<T>(x:T)->T{x}
        #[contract]pub fn run()->bool ensures{result}{
            let heap=BinaryHeap::from([1u32,7,2]);
            let mut other=id(heap);
            other.pop()==Some(7u32) && other.len()==2
        }
    "#,
    );
    let e=diagnostic("struct Record<T>{value:T} type Price=Record<u32>; #[contract]pub fn run(){let p=Price::<u32>{value:1};}");
    assert!(e.contains("concrete owner alias"), "{e}");
}

#[test]
fn owned_scratch_boxes_are_initialized_only_by_safe_checked_writes() {
    let source = r#"
        use alloc::boxed::Box;
        use core::mem::MaybeUninit;
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=2u32;
            let slot=Box::<u32>::new_uninit();
            let mut b=Box::write(slot,{n+=1;n});
            *b+=4;
            let c:Box<MaybeUninit<u32>>=Box::new_zeroed();
            let d=Box::<MaybeUninit<u32>>::write(c,2);
            let e=Box::write(Box::<u32>::new_zeroed(),9);
            let mut f=Box::<u32>::new_uninit();
            let saved=f.write(n);
            *saved+=1;
            *b==7 && n==3 && *d==2 && *e==9 && *saved==4
        }
    "#;
    model(source);
    let bad = proof_error(&source.replace("*b==7", "*b==3"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn boxed_slice_length_is_evaluated_once_and_writes_check_each_range() {
    model(
        r#"
        use alloc::boxed::Box;
        use core::mem::MaybeUninit;
        #[contract]pub fn run()->bool ensures{result}{
            let mut calls=0u32;
            let mut a=Box::<[u32]>::new_uninit_slice({calls+=1;3});
            let size=a.len();
            let first=*a[1].write(6u32);
            let row=a.write_copy_of_slice(&[2u32,4,7]);
            row[0]=first;
            let mut b:Box<[MaybeUninit<u32>]>=Box::new_zeroed_slice(3);
            let second=b.write_clone_of_slice(row);
            let empty=Box::<[u32]>::new_zeroed_slice(0);
            calls==1 && size==3 && empty.is_empty() && second[0]==6 && second[2]==7
        }
    "#,
    );
}

#[test]
fn owned_and_borrowed_pins_restore_the_target_after_mutation() {
    let source = r#"
        use alloc::boxed::Box;
        use core::pin::Pin;
        fn consume<T>(x:Pin<Box<T>>)->T{*Pin::into_inner(x)}
        #[contract]pub fn run()->bool ensures{result}{
            let mut p:Pin<Box<u32>>=Box::pin(2);
            *p+=1;
            let first=*p.as_ref().get_ref();
            p.set(*p+2);
            let a:Pin<&mut u32>=p.as_mut();
            *a.get_mut()+=3;
            let b:Pin<&u32>=p.as_ref();
            let second=*b.get_ref();
            let final_value=consume(p);
            let mut word=10u32;
            let mut view=Pin::new(&mut word);
            view.set(11);
            *Pin::into_inner(view)+=1;
            let mut q=Box::into_pin(Box::new(1u32));
            q.as_mut().set(4);
            let boxed=Pin::into_inner(q);
            first==3 && second==8 && final_value==8 && word==12 && *boxed==4
        }
    "#;
    model(source);
    let err = proof_error(&source.replace("final_value==8", "final_value==5"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn a_named_pin_can_be_reborrowed_for_a_read_then_a_write() {
    model(
        r#"
        use core::pin::Pin;
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=4u32;
            let mut pin=Pin::new(&mut n);
            let before=*pin.as_ref().get_ref();
            pin.as_mut().set(before+3);
            *pin.as_mut().get_mut()+=1;
            let after=*pin.as_ref().get_ref();
            before==4 && after==8 && n==8
        }
    "#,
    );
}

#[test]
fn movable_pointees_retain_inherent_methods_and_explicit_allocation_transfers() {
    model(
        r#"
        use alloc::boxed::Box;
        use core::pin::Pin;
        struct Wallet{balance:u32}
        impl Wallet{fn deposit(&mut self,n:u32){self.balance+=n;}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=Pin::new(Box::new(Wallet{balance:4}));
            v.deposit(2);
            v.balance+=1;
            let b=Box::new(7u32);
            let pinned:Pin<Box<u32>>=b.into();
            let mut owned=Pin::from(Box::new([2u32,3]));
            owned[1]+=2;
            owned.reverse();
            let raw=Box::new(4u32);
            let r:&mut u32=Box::leak(raw);
            *r+=5;
            let x=*Pin::new(&v.balance).get_ref();
            x==7 && *pinned==7 && owned[0]==5 && *r==9
        }
    "#,
    );
}

#[test]
fn uninitialized_cells_and_slices_check_shape_consumption_and_live_loans() {
    let pre = "use alloc::boxed::Box;use core::mem::MaybeUninit;";
    for (body,msg) in [
        ("let a=Box::<u32>::new_uninit_slice(2);","Box::<[T]>"),
        ("let a=Box::new_zeroed_slice(4);","specify"),
        ("let b=Box::<[u32]>::new_uninit_slice(1);b[0].write(1);","mutable binding"),
        ("let b=Box::<[u32]>::new_zeroed_slice(2);b.assume_init();","checked initialization"),
        ("let mut b=Box::<[u32]>::new_zeroed_slice(2);let v=b[0].write(1);let q=b[1].write(2);*v=4;","borrowed"),
        ("let b=Box::<u32>::new_uninit();let first=Box::write(b,1);let second=Box::write(b,2);","consumed"),
        ("let b=Box::<u32>::new_uninit();let second=Box::<MaybeUninit<bool>>::write(b,true);","disagrees"),
        ("let b=MaybeUninit::<u32>::uninit();let c=Box::write(b,1);","consumes"),
        ("let b=Box::write(Box::new(1u32),2u32);","Box::new_uninit"),
        ("let b:Box<[u32]>=Box::<[u32]>::new_uninit_slice(3);","MaybeUninit"),
        ("let b:Box<MaybeUninit>=Box::<u32>::new_uninit();","Box<MaybeUninit<T>>"),
        ("let b=Box::<u32>::new_uninit();let bad=Box::write(b,true);","expected U32"),
        ("let b:Box<MaybeUninit<u32>>=Box::<i64>::new_zeroed();","must agree"),
        ("let b:u32=Box::<u32>::new_zeroed();","boxed scratch annotation"),
        ("let b:&u32=Box::<u32>::new_zeroed();","boxed scratch annotation"),
        ("let b:Box<u32>=Box::<[u32]>::new_zeroed_slice(2);","MaybeUninit"),
        ("let b:Box<(u32,bool)>=Box::<u32>::new_zeroed();","MaybeUninit"),
        ("let b=Box::<()>::new_zeroed();","needs storage"),
        ("let b=Box::<[(u32,u32)]>::new_uninit_slice(1);","known wasm32"),
        ("let b=Box::<u32>::new_zeroed::<u32>();","directly in the body"),
        ("let _=Box::<u32>::new_zeroed();","local name"),
        ("let ref b=Box::<u32>::new_zeroed();","directly to one local")
    ] {
        let err=diagnostic(&format!("{pre} #[contract]pub fn run(){{{body}}}"));
        assert!(err.contains(msg),"{body} returned {err}");
    }
}

#[test]
fn pins_are_local_and_cannot_copy_or_modify_shared_owners() {
    let pre = "use alloc::boxed::Box;use core::pin::Pin;";
    let err = diagnostic(&format!(
        "{pre} #[contract]pub fn run(p:Pin<Box<u32>>)->u32{{*p}}"
    ));
    assert!(err.contains("Pin<Box<T>> is local"), "{err}");
    for (body, msg) in [
        ("let p=Pin::new(2u32);", "owned Box"),
        ("let p:Pin<u32>=Pin::new(2u32);", "sized Box"),
        ("let p=Pin::into_inner(Box::new(1u32));", "pinned value"),
        ("let p=Box::pin(1u32);p.as_mut().set(3);", "mutable local"),
        (
            "let p=Box::pin(1u32);let q=p.as_ref();q.set(3);",
            "exclusive view",
        ),
        (
            "let p=Box::pin(1u32);let q=p.as_ref().get_mut();",
            "exclusive view",
        ),
        (
            "let mut p=Box::pin(1u32);let q=p.as_mut().get_ref();",
            "use get_mut",
        ),
        (
            "let p=Box::pin(1u32);let q:Pin<&mut u32>=p.as_ref();",
            "annotate",
        ),
        (
            "let p=Box::pin(1u32);let q:Pin<&i32>=p.as_ref();",
            "does not match",
        ),
        (
            "let a=Box::new(4u32);let p=Pin::new(a);let stale=*a;",
            "consumed",
        ),
        (
            "let a=Box::new(4u32);let p=Box::leak(a);let stale=*a;",
            "consumed",
        ),
        (
            "let a=Box::new(4u32);let p=Box::leak(&a);",
            "borrowed allocation",
        ),
        ("let p=Box::leak(2u32);", "owned Box"),
        (
            "let mut p=Box::pin(1u32);p.set({*p=3;4});",
            "while evaluating",
        ),
    ] {
        let err = diagnostic(&format!("{pre} #[contract]pub fn run(){{{body}}}"));
        assert!(err.contains(msg), "{body} returned {err}");
    }
}

#[test]
fn boxed_slice_conversions_move_named_owners_and_copy_borrowed_windows() {
    let source = r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut base=[1u32,2,3];
            let mut slab=Box::<[u32]>::from(&base[..2]);
            slab[0]=7;
            let keep=slab.clone();
            let moved=slab;
            let view=keep.as_ref();
            let copied=Vec::from(moved);
            let mut other:Box<[u32]>=(&mut base[1..]).into();
            #[bounded(1)] other.as_mut().reverse();
            let back:Vec<u32>=other.into();
            copied[0]==7 && copied.capacity()==2 && view[0]==7 &&
                base[0]==1 && base[1]==2 && back[0]==3 && back[1]==2 && back.capacity()==2
        }
    "#;
    model(source);
    let e = proof_error(&source.replace("base[0]==1", "base[0]==7"));
    assert!(e.contains("ensures"), "{e}");
}

#[test]
fn slice_defaults_arrays_and_late_initialized_boxes_extract_the_same_elements() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let empty=Box::<[u32]>::default();
            let mut from_array:Box<[u32]>=Box::new([1,2]);
            let detached=Box::<[u32]>::from([5,6,7]).into_vec();
            let source=Vec::from([8u32,9]);
            let boxed:Box<[u32]>=Box::from(source);
            from_array[1]=boxed[0];
            let b=Box::leak(boxed);
            b[0]+=1;
            let a:Box<u32>=2u32.into();
            let c:Box<u32>=Into::into(7u32);
            let d:Box<u32>=From::from(9u32);
            let original:Box<u32>=Box::from(d);
            empty.is_empty() && from_array[1]==8 && detached[2]==7 && b[0]==9 &&
            *a==2 && *c==7 && *original==9
        }
    "#,
    );
}

#[test]
fn fixed_box_conversions_recover_the_original_vec_or_slice_on_length_mismatch() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let src=Vec::from([9u32,3,4]);
            let mut table:Box<[u32;3]>=src.try_into().unwrap();
            table.reverse();
            let old=Vec::from([1u32,2]);
            let rejected=Box::<[u32;3]>::try_from(old).unwrap_err();
            let wrong=Box::<[u32]>::from([3,6,9]);
            let result_box:Result<Box<[u32;2]>,_>=wrong.try_into();
            let back=result_box.unwrap_err().into_vec();
            let ok:Result<Box<[u32;2]>,Vec<u32>>=TryFrom::try_from(Vec::from([5u32,7]));
            let pair=ok.unwrap();
            table[0]==4 && rejected[1]==2 && back[1]==6 && pair[0]==5
        }
    "#,
    );
}

#[test]
fn fixed_targets_infer_empty_vectors_and_preserve_capacity_on_rejection() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut v=Box::<[u32;2]>::try_from(Vec::with_capacity(4)).unwrap_err();
            let empty=Box::<[i64;1]>::try_from(Vec::new()).unwrap_err();
            v.push(9u32);
            v.len()==1 && v[0]==9 && v.capacity()==4 && empty.is_empty()
        }
    "#,
    );
}

#[test]
fn owned_text_can_be_consumed_as_boxed_utf8_bytes() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::string::String;
        #[contract]pub fn run()->bool ensures{result}{
            let s=String::from("ab");
            let b:Box<str>=s.into();
            let bytes:Box<[u8]>=b.into();
            let literal=Box::<str>::from("c");
            bytes.len()==2 && bytes[1]==98 && literal.len()==1
        }
    "#,
    );
}

#[test]
fn erased_values_recover_the_original_after_a_failed_concrete_downcast() {
    let source = r#"
        use alloc::boxed::Box;
        use core::any::Any;
        struct Ticket(u32);
        #[contract]pub fn run()->bool ensures{result}{
            let mut calls=0u32;
            let item:Box<dyn Any>=Box::new(Ticket({calls+=1;9}));
            let matches=item.is::<Ticket>();
            let retry=item.downcast::<u32>().unwrap_err();
            let mut ticket=retry.downcast::<Ticket>().unwrap();
            ticket.0+=1;
            let word=Box::new(3usize) as Box<dyn Any>;
            let tested=word.is::<usize>() && !word.is::<u32>();
            let number=word.downcast::<usize>().unwrap();
            let simple:Box<dyn Any>=Box::new(6u32);
            let recovered=*simple.downcast::<u32>().unwrap();
            calls==1 && matches && tested && *number==3 && ticket.0==10 && recovered==6
        }
    "#;
    model(source);
    let bad = proof_error(&source.replace("ticket.0==10", "ticket.0==9"));
    assert!(bad.contains("ensures"), "{bad}");
}

#[test]
fn raw_box_positions_are_non_null_opaque_and_consumed_once() {
    model(
        r#"
        use alloc::boxed::Box;
        #[contract]pub fn run()->bool ensures{result}{
            let mut n=0u32;
            let p:*mut u32=Box::into_raw(Box::new({n+=1;5u32}));
            let other=p.wrapping_add(1);
            let edge=Box::<u8>::into_raw(Box::new(1u8));
            !p.is_null() && p!=other && p==other.wrapping_sub(1) && n==1 && !edge.is_null()
        }
    "#,
    );
    for (body, message) in [
        (
            "let x=Box::new(1u32);let p=Box::into_raw(x);let y=*x;",
            "consumed",
        ),
        ("let p=Box::into_raw(1u32);", "sized owned box"),
        (
            "let x=Box::new(1u32);let p=Box::into_raw(&x);",
            "borrowed allocation",
        ),
        (
            "let x=Box::new(1u32);let p=Box::into_raw(x);let y=*p;",
            "unsupported unary",
        ),
        (
            "let p=Box::into_raw::<u32>(Box::new(1u32));",
            "contract body",
        ),
    ] {
        let err = diagnostic(&format!(
            "use alloc::boxed::Box; #[contract]pub fn run(){{{body}}}"
        ));
        assert!(err.contains(message), "{body} returned {err}");
    }
}

#[test]
fn buffers_preserve_all_five_exports_and_prove_the_rust_guest() {
    use rattle_soroban::{compile_unverified, inspect_sdk_wasm};
    let source = include_str!("../../parity/buffers/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/buffers/contract.rt"));
    let body = source
        .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
        .unwrap();
    model(body);
    let error = proof_error(&body.replace("result == code.saturating_add(1)", "result == code"));
    assert!(error.contains("ensures"), "{error}");
    let output = compile_unverified(source).unwrap();
    assert_eq!(output.wasm, compile_unverified(reference).unwrap().wasm);
    let metadata = inspect_sdk_wasm(&output.wasm).unwrap();
    assert_eq!(metadata.specification.len(), 5);
    assert_eq!(metadata.functions.len(), 5);
}

#[test]
fn method_calls_on_extracted_pin_and_box_places_write_back_the_visible_owner() {
    model(
        r#"
        use alloc::boxed::Box;
        use core::pin::Pin;
        struct Amount(u32);
        impl Amount {fn bump(&mut self){self.0+=1;}}
        #[contract]pub fn run()->bool ensures{result}{
            let mut pinned=Box::pin(Amount(1));
            pinned.as_mut().get_mut().bump();
            let mut separate=Amount(5);
            Pin::new(&mut separate).get_mut().bump();
            let mut other=Box::pin(Amount(10));
            let view=other.as_mut();
            view.get_mut().bump();
            pinned.0==2 && separate.0==6 && other.0==11
        }
    "#,
    );
}

#[test]
fn slice_transfer_keeps_the_relative_position_but_cloning_preserves_independence() {
    model(
        r#"
        use alloc::boxed::Box;
        #[contract]pub fn run()->bool ensures{result}{
            let b=Box::<[u32]>::from([1,2]);
            let before=b.as_ptr();
            let mut moved=b;
            let copy=moved.clone();
            moved[0]=4;
            let after=moved.as_ptr();
            before==after && moved[0]==4 && copy[0]==1
        }
    "#,
    );
}

#[test]
fn failed_fixed_length_checks_recover_capacity_without_an_extra_allocation() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut items=Vec::<u32>::with_capacity(9);
            items.push(3);
            let old=Box::<[u32;2]>::try_from(items).unwrap_err();
            old.capacity()==9 && old[0]==3
        }
    "#,
    );
}

#[test]
fn temporary_and_inline_boxed_slices_preserve_actual_element_values() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=Box::<[u32]>::from([8;2]);
            let b=Box::<[u32]>::from(Vec::new());
            let c=Box::<[u32;2]>::try_from(Box::<[u32]>::from([4,5])).unwrap();
            let base:[u32;2]=[8,9];
            let d=Box::<[u32]>::from(&base[..]);
            let e=Vec::from(Box::<[u32]>::from([1,2]));
            let f=Box::<[u32]>::from(a.clone());
            let r=Box::<[u32]>::leak(a);
            r[0]+=1;
            b.len()==0 && c[0]==4 && d[0]==8 && e[0]==1 && f[0]==8 && r[0]==9
        }
    "#,
    );
}

#[test]
fn a_failed_named_conversion_delivers_the_original_allocation_to_the_error_arm() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let mut items=Vec::<u32>::with_capacity(7);
            items.push(6);
            let trial=Box::<[u32;2]>::try_from(items);
            let mut restored=trial.expect_err("wrong number of entries");
            restored.push(3);
            let check=Box::<[u32;3]>::try_from(restored);
            match check {
                Err(old) => old.capacity()==7 && old.len()==2 && old[1]==3,
                Ok(_) => false,
            }
        }
    "#,
    );
}

#[test]
fn boxed_scratch_initialization_can_infer_a_payload_through_a_callback() {
    model(
        r#"
        use alloc::boxed::Box;
        #[contract]pub fn run()->bool ensures{result}{
            let slot=Box::<u32>::new_uninit();
            let first=Some(5u32).map(move |n|*Box::write(slot,n)).unwrap();
            let second=Box::write(Box::new_zeroed(),3u32);
            let third:Box<u32>=Box::write(Box::new_uninit(),7);
            first==5 && *second==3 && *third==7
        }
    "#,
    );
}

#[test]
fn pin_views_and_leaked_temporary_reads_keep_the_selected_value() {
    for (expression, expected) in [
        ("Pin::new(&n).saturating_add(1)", 5),
        ("Pin::new(&mut n).get_mut().saturating_add(2)", 6),
        ("Pin::into_inner(Pin::new(&n)).saturating_add(3)", 7),
        ("Box::leak(Box::new(3u32)).saturating_add(1)", 4),
        ("Box::new(3u32).wrapping_add(1)", 4),
    ] {
        let source=format!("use alloc::boxed::Box;use core::pin::Pin; #[contract]pub fn run()->u32 ensures{{result=={expected}}}{{let mut n=4u32;{expression}}}");
        model(&source);
    }
    model(
        r#"
        use alloc::boxed::Box;
        use core::pin::Pin;
        fn id<T>(x:T)->T{x}
        #[contract]pub fn run()->bool ensures{result}{
            let owned=Box::pin(7u32);
            let detached=id(owned);
            detached.saturating_add(2)==9
        }
    "#,
    );
}

#[test]
fn local_owner_named_pin_has_its_own_constructors() {
    model(
        r#"
        struct Pin(u32);
        impl Pin{ fn new(value:u32)->Self{Self(value)} }
        #[contract]pub fn run()->bool ensures{result}{Pin::new(4).0==4}
    "#,
    );
}

#[test]
fn direct_slices_preserve_length_and_positions_through_moves_and_leaks() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let a=Box::<[u32]>::from([3,5]);
            let count=(*a).len();
            let before=a.as_ptr();
            let b=Box::leak(a);
            let after=b.as_ptr();
            let c=Box::<[u32]>::from(Box::<[u32]>::from([7,8]));
            let d:Vec<u32>=Vec::from([5u32,9]).into_boxed_slice().into();
            let e:Box<[u32;2]>=Box::<[u32;2]>::try_from(c).unwrap();
            count==2 && before==after && d[1]==9 && e[1]==8
        }
    "#,
    );
}

#[test]
fn an_explicit_pointer_sized_box_keeps_its_rust_identity_after_retry() {
    model(
        r#"
        use core::any::Any;
        use alloc::boxed::Box;
        #[contract]pub fn run()->bool ensures{result}{
            let erased:Box<dyn Any>=Box::<usize>::new(7);
            let retry:Box<dyn Any>=erased.downcast::<u32>().unwrap_err();
            let explicit=retry.is::<usize>();
            let n=retry.downcast::<usize>().unwrap();
            let other:Box<dyn Any>=Box::new(true);
            explicit && *n==7 && *other.downcast::<bool>().unwrap()
        }
    "#,
    );
    model(
        r#"
        struct Badge(u32);
        impl Badge { fn is(&self,n:u32)->bool{self.0==n} }
        #[contract]pub fn run()->bool ensures{result}{
            let first=Badge(3);
            first.is(3)&&Badge(5).is(5)
        }
    "#,
    );
}

fn check_box_cases(cases: &[(&str, &str)]) {
    let uses = "use alloc::boxed::Box;use alloc::vec::Vec;use core::any::Any;use core::pin::Pin;";
    for (statement, expected) in cases {
        let source = format!("{uses} #[contract]pub fn run(){{{statement}}}");
        let error = diagnostic(&source);
        assert!(
            error.contains(expected),
            "{statement} expected {expected:?} got {error}"
        );
    }
}

#[test]
fn a_box_cannot_lose_borrow_modes_or_create_an_invalid_slice_conversion() {
    check_box_cases(&[
        ("let x=3u32;let b=Box::<u32>::from(&x);", "owned value"),
        ("let x=3u32;let b=Box::new(&x);", "owned value"),
        ("let mut x=3u32;let b=Box::pin(&mut x);", "owned value"),
        ("let b=Box::<[u32]>::from(3i32);", "matching array"),
        ("let b=Box::<str>::from(4u32);", "UTF-8 text"),
        ("let b=Box::<[u32;2]>::try_from([4u32,5]);", "owned Vec"),
        (
            "let b=Box::<[u32;2]>::try_from(Vec::from([4i32,5]));",
            "element type",
        ),
        ("let b=Box::try_from(Vec::from([3u32]));", "specify Box"),
        ("let b=TryFrom::try_from(Vec::from([3u32]));", "try_from"),
        ("let v:Vec<u32>=true.into();", "into"),
        ("let b=Box::<[u32]>::new([4u32,5]);", "allocate an array"),
        (
            "let b:Box<[u32]>=Box::new(Vec::from([4u32,5]));",
            "owned array",
        ),
        (
            "let b=Box::<[u32]>::from([4,5]);let v:Vec<i32>=b.into();",
            "same element",
        ),
        (
            "let b=Box::<[u32]>::from([1,2]);let v=b.into_vec();let stale=b.len();",
            "consumed",
        ),
        (
            "let s=Box::write(Vec::<u32>::new(),1u32);",
            "boxed uninitialized storage",
        ),
    ]);
}

#[test]
fn pin_views_are_exclusive_typed_places_and_must_be_bound_directly() {
    check_box_cases(&[
        (
            "let p=Box::pin(3u32);let r:&u32=p.as_ref();",
            "annotate a pin view",
        ),
        (
            "let p=Box::pin(3u32);let r:Pin<u32>=p.as_ref();",
            "annotate a pin view",
        ),
        ("let p=Box::pin(3u32);let _=p.as_ref();", "one local name"),
        (
            "let p=Box::pin(3u32);let ref r=p.as_ref();",
            "view directly",
        ),
        (
            "let x=Box::new(3u32);let ptr=Box::leak::<u32>(x);",
            "function body",
        ),
    ]);
}

#[test]
fn only_a_concrete_nongeneric_owned_witness_can_be_erased_and_recovered() {
    check_box_cases(&[
        ("let e:Box<dyn Missing>=Box::new(3u32);", "core::any::Any"),
        ("let e:Box<dyn Any>=3u32;", "sized Box"),
        (
            "let b=Box::new(3u32);let e:Box<dyn Any>=b;",
            "directly from",
        ),
        (
            "let e:Box<dyn Any>=Box::<u32>::from(3u32);",
            "directly from",
        ),
        ("let e:Box<dyn Any>=Box::new([3u32,5]);", "nongeneric"),
        ("let _:Box<dyn Any>=Box::new(3u32);", "directly to a name"),
        (
            "let e:Box<dyn Any>=Box::new(3u32);let n=e.downcast();",
            "one concrete",
        ),
        ("let n=Box::new(3u32).downcast::<u32>();", "erased Box"),
        (
            "let e:Box<dyn Any>=Box::new(3u32);let n=e.downcast::<u32>();let again=e.is::<u32>();",
            "consumed",
        ),
    ]);
}

#[test]
fn named_and_transformed_checked_boxes_extract_without_a_second_conversion() {
    model(
        r#"
        use alloc::boxed::Box;
        use alloc::vec::Vec;
        #[contract]pub fn run()->bool ensures{result}{
            let converted=Box::<[u32;2]>::try_from(Vec::from([9u32,6]));
            let first:Box<[u32;2]>=converted.unwrap();
            let second:Box<[u32;2]>=Box::<[u32;2]>::try_from(Vec::from([2u32,7])).ok().unwrap();
            first[1]==6 && second[0]==2
        }
    "#,
    );
    let error=diagnostic("use alloc::boxed::Box; #[contract]pub fn run()->u32 ensures{*Box::write(Box::new_uninit(),4u32)==result}{4}");
    assert!(
        error.contains("initialize boxed scratch in the contract body"),
        "{error}"
    );
}
