use crate::{error, model};

#[path = "byte_copy.rs"]
mod byte_copy;

#[path = "indexed_iterators.rs"]
mod indexed_iterators;

#[path = "vector_extend.rs"]
mod vector_extend;

#[test]
fn local_collections_distinguish_sdk_maps_from_ordered_trees() {
    model(
        r#"
        use alloc::collections::BTreeMap;
        #[contractimpl] impl Test {
            pub fn run(e:Env, n:u32) -> u32 reads{} ensures{result == n} {
                let mut sdk = Map::<u32,u32>::new(&e);
                let mut local = BTreeMap::<u32,u32>::new();
                sdk.set(1, n);
                local.insert(1, sdk.get(1).unwrap());
                sdk.remove(1);
                let old = local.remove(&1).unwrap();
                assert!(sdk.is_empty() && local.is_empty());
                old
            }
        }"#,
    );
}

#[test]
fn local_collections_keep_an_erased_input_available_after_a_failed_downcast() {
    model(
        r#"
        use alloc::boxed::Box;
        use core::any::Any;
        #[contracttype] pub struct Ticket { pub code: u32 }
        #[contractimpl] impl Test {
            pub fn unpack(v:u32) -> u32 reads{} ensures{result == v} {
                let value:Box<dyn Any> = Box::new(v);
                assert!(value.is::<u32>() && !value.is::<usize>());
                let retry = value.downcast::<usize>().unwrap_err();
                let code = *retry.downcast::<u32>().unwrap();
                let ticket = Box::new(Ticket{code}) as Box<dyn Any>;
                assert!(ticket.is::<Ticket>());
                ticket.downcast::<Ticket>().unwrap().code
            }
            pub fn word(v:u32) -> u32 reads{} ensures{result == v} {
                let value = Box::new(v as usize) as Box<dyn Any>;
                let retry:Box<dyn Any> = value.downcast::<u32>().unwrap_err();
                assert!(retry.is::<usize>());
                *retry.downcast::<usize>().unwrap() as u32
            }
            pub fn claim(input:Ticket) -> u32 reads{} ensures{result == input.code} {
                let value:Box<dyn Any> = Box::new(input);
                let retry = value.downcast::<u32>().unwrap_err();
                retry.downcast::<Ticket>().unwrap().code
            }
        }"#,
    );
}

#[test]
fn local_collections_do_not_invent_an_erased_type_for_a_generic_helper() {
    let err = error(
        r#"
        use alloc::boxed::Box;
        use core::any::Any;
        fn consume<T>(_item:T) -> bool { true }
        #[contractimpl] impl Test {
            pub fn run(v:u32) -> bool {
                let value:Box<dyn Any> = Box::new(v);
                consume(value)
            }
        }"#,
    );
    assert!(
        err.contains("unsupported Soroban type") && err.contains("Any"),
        "{err}"
    );
}

#[test]
fn local_collections_keep_erased_boxes_out_of_sdk_signatures() {
    for method in [
        "pub fn input(value:Box<dyn Any>)->bool { value.is::<u32>() }",
        "pub fn output(n:u32)->Box<dyn Any> { Box::new(n) }",
    ] {
        let err = error(&format!(
            "use alloc::boxed::Box; use core::any::Any; #[contractimpl] impl Test {{ {method} }}"
        ));
        assert!(
            err.contains("unsupported Soroban type") && err.contains("Any"),
            "{err}"
        );
    }
}

#[test]
fn a_local_try_result_cannot_be_stored_as_a_guest_vector() {
    let err=error("#[contractimpl] impl Test { pub fn save(e:Env,v:Vec<u32>){ let n=v.try_first(); e.storage().instance().set(&1u32,&n); } }");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_cast_to_val_cannot_expose_private_result_tags() {
    let err =
        error("#[contractimpl] impl Test { pub fn take(v:Vec<u32>)->Val{ v.try_first() as Val } }");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_local_search_result_cannot_be_a_contract_return_value() {
    let err =
        error("#[contractimpl] impl Test { pub fn take(v:Vec<u32>)->Val{ v.binary_search(0) } }");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_tuple_cannot_hide_a_local_result_during_xdr_encoding() {
    let err=error("#[contractimpl] impl Test { pub fn encode(e:Env,v:Vec<u32>)->Bytes{ (1u32, v.try_first()).to_xdr(&e) } }");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_raw_host_call_cannot_observe_private_result_payloads() {
    let err=error("#[contractimpl] impl Test { pub fn encode(v:Vec<u32>)->Bytes{ host::serialize_to_bytes(v.try_first()) } }");
    assert!(err.contains("local SDK result"), "{err}");
}

#[test]
fn a_pop_from_a_temporary_keeps_the_original_vector() {
    model("#[contractimpl] impl Test { pub fn pick(v:Vec<u32>)->Option<u32> reads { } ensures { result == v.last() } { v.clone().pop_back() } }");
}

#[test]
fn a_temporary_push_cannot_implicitly_return_the_updated_vector() {
    let err = error(
        "#[contractimpl] impl Test { pub fn pick(v:Vec<u32>)->Vec<u32>{ v.clone().push_back(1) } }",
    );
    assert!(err.contains("expected Vec(U32), got Void"), "{err}");
}

// The SDK's symbol lookup may abort before a ConversionError can be built.
#[test]
fn fallible_union_decoding_cannot_claim_unconditional_success() {
    let message = crate::rejected(
        "#[contracttype] pub enum Action { Mint(u32), None }
        #[contractimpl] impl Test {pub fn check(v:Vec<Action>)->bool
        requires { true } ensures { result } {let _=v.try_first(); true}}",
    );
    assert!(
        message.contains("guard") || message.contains("precondition"),
        "{message}"
    );
}

#[test]
fn a_tuple_struct_can_reach_a_union_inside_a_tuple_and_option() {
    let err = crate::rejected(
        "#[contracttype] pub enum Tag { A, B }
        #[contracttype] pub struct T(pub (u32,Option<Tag>));
        #[contractimpl] impl Test {pub fn check(v:Vec<T>)->bool
        requires { true } ensures { result } {let _=v.try_first(); true}}",
    );
    assert!(
        err.contains("guard") || err.contains("precondition"),
        "{err}"
    );
}

#[test]
fn integer_enums_use_an_ordinary_conversion_failure() {
    model(
        "#[contracttype] #[repr(u32)] pub enum Price { Free=0, Paid=1 }
        #[contractimpl] impl Test {pub fn check(v:Vec<Price>)->bool
        requires { true } ensures { result } {let _=v.try_first(); true}}",
    );
}

#[test]
fn an_array_argument_cannot_be_confused_with_an_arbitrary_integer() {
    let err = error(
        "#[contractimpl] impl Test { pub fn check(e:Env)->Bytes{ Bytes::from_array(&e,&42u32) } }",
    );
    assert!(err.contains("expected a fixed-size byte array"), "{err}");
}

#[test]
fn a_repeated_array_is_limited_before_allocating_the_literal() {
    let err=error("#[contractimpl] impl Test { pub fn check(e:Env)->Bytes{ Bytes::from_slice(&e,&[0;65537]) } }");
    assert!(err.contains("65536"), "{err}");
}

#[test]
fn a_byte_literal_has_the_same_bound_as_an_array() {
    let digits = "0".repeat(65536 * 2 + 1);
    let err = error(&format!(
        "#[contractimpl] impl Test {{ pub fn check(e:Env)->Bytes{{ bytes!(&e,0x{digits}) }} }}"
    ));
    assert!(err.contains("65536"), "{err}");
}

#[test]
fn a_decimal_number_is_not_a_byte_literal() {
    let err = error("#[contractimpl] impl Test { pub fn check(e:Env)->Bytes{ bytes!(&e,256) } }");
    assert!(err.contains("0x or 0b"), "{err}");
}

#[test]
fn a_fixed_byte_macro_requires_an_argument() {
    let err = error("#[contractimpl] impl Test { pub fn check(e:Env)->BytesN<1>{ bytesn!(&e) } }");
    assert!(err.contains("bytesn!(&env"), "{err}");
}

#[test]
fn a_vector_reference_is_not_an_array_initializer() {
    let err=error("#[contractimpl] impl Test { pub fn check(e:Env,v:Vec<u32>)->Vec<u32>{ Vec::from_array(&e,v) } }");
    assert!(err.contains("expected an array literal"), "{err}");
}

#[test]
fn concatenation_requires_a_vector_of_vectors() {
    let err =
        error("#[contractimpl] impl Test { pub fn join(v:Vec<u32>)->Vec<u32>{ v.concat() } }");
    assert!(err.contains("vector of vectors"), "{err}");
}

#[test]
fn copy_from_slice_requires_rust_bytes_even_when_an_sdk_object_has_a_known_width() {
    let err=error("#[contractimpl] impl Test { pub fn copy(b:Bytes, x:BytesN<2>){let mut s=b; s.copy_from_slice(0,&x);} }");
    assert!(err.contains("borrowed &[U8]"), "{err}");
}

#[test]
fn to_buffer_needs_a_const_size() {
    let err = error("#[contractimpl] impl Test { pub fn copy(b:Bytes){let _=b.to_buffer();} }");
    assert!(err.contains("to_buffer::<N>"), "{err}");
}

#[test]
fn array_copy_needs_a_mutable_reference() {
    let err=error("#[contractimpl] impl Test { pub fn copy(b:Bytes){let mut s=[0;2];b.copy_into_slice(&s);} }");
    assert!(err.contains("&mut array"), "{err}");
}

#[test]
fn array_copy_needs_a_mutable_binding() {
    let err=error("#[contractimpl] impl Test { pub fn copy(b:Bytes){let s=[0;2];b.copy_into_slice(&mut s);} }");
    assert!(err.contains("use let mut s"), "{err}");
}

#[test]
fn array_copy_needs_a_fixed_size_destination() {
    let err=error("#[contractimpl] impl Test { pub fn copy(b:Bytes){let mut s=b.clone();b.copy_into_slice(&mut s);} }");
    assert!(err.contains("fixed-size byte array"), "{err}");
}

#[test]
fn overwritten_bytes_and_the_gap_are_visible_to_proofs() {
    model("#[contractimpl] impl Test {pub fn copy(e:Env)->Bytes
        reads { } ensures { result.len() == 5 && result.get_unchecked(0)==8 && result.get_unchecked(1)==0 && result.get_unchecked(3)==4 }
        {let mut b=Bytes::from_slice(&e,&[8]); b.copy_from_slice(3,&[4,5]); b}}");
}

#[test]
fn a_checked_dynamic_value_keeps_its_presence_independent_of_its_tag() {
    model(
        "#[contractimpl] impl Test {pub fn f(v:Vec<Val>)->bool
        reads {} ensures {result == (v.len() > 0)}
        {v.try_first().unwrap().is_some()}}",
    );
}

#[path = "recovery.rs"]
mod recovery;

#[test]
fn an_opaque_allocation_error_cannot_be_unwrapped_or_retyped() {
    for (tail, reason) in [
        ("let _ = r.unwrap_err();", "match Err(_)"),
        (
            "if let Err(e) = r { let _ = Error::from(e); }",
            "use Err(_)",
        ),
        ("let _: Result<(), ConversionError> = r;", "expected"),
    ] {
        let msg = error(&format!(
            r#"use alloc::vec::Vec as Buffer;
            #[contractimpl] impl Test {{
                pub fn check(n: u32) {{
                    let mut values = Buffer::from([n]);
                    let r = values.try_reserve(n as usize);
                    {tail}
                }}
            }}"#
        ));
        assert!(msg.contains(reason), "{tail} {msg}");
    }
}

#[test]
fn an_unknown_local_result_operation_is_rejected() {
    let err =
        error("#[contractimpl] impl Test {pub fn f(v:Vec<u32>)->bool {v.try_first().is_some()}}");
    assert!(err.contains("unsupported operation"), "{err}");
}

#[test]
fn fallible_iteration_over_a_scalar_is_rejected() {
    let err = error("#[contractimpl] impl Test {pub fn f(v:u32){for _ in v.try_iter() {}}}");
    assert!(err.contains("vector or map"), "{err}");
}

#[test]
fn a_discarded_iterator_element_still_checks_the_index() {
    model("#[contractimpl] impl Test {pub fn f(v:Vec<u32>)->u32 reads { } ensures { result<=v.len() } {let mut n=0u32; #[bounded(2)] for _ in v.try_iter() { n+=1; } n}}");
}

#[test]
fn a_field_update_cannot_silently_modify_a_temporary_copy() {
    let err=error("#[contracttype] pub struct Block { pub v:Vec<u32> } #[contractimpl] impl Test {pub fn f(b:Block){b.v.push_back(1);}}");
    assert!(err.contains("mutable local"), "{err}");
}

#[test]
fn parentheses_do_not_turn_a_local_into_a_temporary() {
    model("#[contractimpl] impl Test {pub fn f(v:Vec<u32>)->Vec<u32> reads { } ensures { result.len()==v.len()+1 }{let mut b=v;(b).push_back(1);b}}");
}

#[test]
fn mutable_iteration_materializes_a_fallible_result() {
    model("#[contractimpl] impl Test {pub fn f(v:Vec<u32>)->u32 reads { } ensures { result<=v.len() } {let mut n=0u32; #[bounded(2)] for mut item in v.try_iter() {if item.is_ok(){n+=1;}} n}}");
}

#[test]
fn map_access_cannot_use_a_vector_endpoint() {
    let msg =
        error("#[contractimpl] impl Test {pub fn f(m:Map<u32,u32>)->bool{m.try_first().is_ok()}}");
    assert!(msg.contains("unsupported lookup try_first"), "{msg}");
}

#[test]
fn rattle_wide_integer_masks_are_applied_to_every_limb() {
    model("#[contractimpl] impl Test {pub fn masks(x:U256,y:U256)->(U256,U256,U256) reads {} {(x&y,x|y,x^y)}}");
}

#[test]
fn a_shared_map_choice_chain_keeps_unknown_values_unconstrained() {
    // Swapping the local maps shares both alternatives at every step.
    // An observer must never expand that shared graph exponentially or
    // assume the key is present when the traversal limit is reached.
    let swaps = (0..11)
        .map(|i| {
            format!(
                "if mask & {}u32 != 0 {{let tmp=left.clone();left=right.clone();right=tmp;}}",
                1 << i
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let source=format!("#[contractimpl] impl Test {{pub fn f(a:Map<u32,u32>,b:Map<u32,u32>,mask:u32,k:u32)->Option<u32> ensures {{ result==Some(42) }} {{let mut left=a;let mut right=b; {swaps} left.get(k)}}}}");
    let message = crate::rejected(&source);
    assert!(message.contains("ensures"), "{message}");
}

#[test]
fn repeated_doubling_preserves_an_exact_vector_length() {
    let doubles = (0..10)
        .map(|i| format!("let copy{i}=v.clone();v.append(&copy{i});"))
        .collect::<Vec<_>>()
        .join("\n");
    model(&format!("#[contractimpl] impl Test {{pub fn f(e:Env)->u32 ensures {{ result==1024 }} {{let mut v=vec![&e,9u32]; {doubles} v.len()}}}}"));
}

#[test]
fn sparse_record_lookup_requires_symbol_keys_even_when_all_fields_are_optional() {
    let err = crate::rejected(
        "#[contracttype] pub struct Receipt {pub note:Option<u32>}
        #[contractimpl] impl Test {pub fn check(v:Vec<Receipt>)->bool
        requires {true} ensures {result} {let _=v.try_first(); true}}",
    );
    assert!(
        err.contains("guard") || err.contains("precondition"),
        "{err}"
    );
}

#[test]
fn conversion_errors_can_be_mapped_and_vector_insertion_remains_an_sdk_call() {
    model(
        "#[contractimpl] impl Test { pub fn f(mut a:Vec<u32>)->bool reads {} {
        let _out=a.insert(0,7);
        a.try_first().map_err(|_|1u32).is_ok()
    } }",
    );
}

#[test]
fn mutating_sdk_methods_respect_exclusive_local_borrows() {
    for body in [
        "let mut b=[0u8;2];let r=&mut b; bytes.copy_into_slice(&mut b);r[0]=1;",
        "let mut n=0u64;let r=&mut n; e.prng().fill(&mut n); *r=0;",
    ] {
        let msg = error(&format!(
            "#[contractimpl] impl Test {{ pub fn update(e:Env,bytes:Bytes){{ {body} }} }}"
        ));
        assert!(msg.contains("already mutably borrowed"), "{body}: {msg}");
    }
    assert!(error("#[contractimpl] impl Test {pub fn temp()->u32 reads {} { let n=Some(1u32).insert(2); *n }}").contains("unsupported unary"));
}

#[test]
fn array_entries_need_two_fields_and_sdk_representations() {
    for (items, expect) in [
        ("[1u32,2]", "array of (key, value)"),
        ("[(1u32,2u32,3u32)]", "map entry expects 2"),
        ("[(1u8,2u32)]", "local"),
    ] {
        let msg=error(&format!("#[contractimpl] impl Test{{pub fn run(e:Env){{let items={items}; let _=Map::from_array(&e,items);}}}}"));
        assert!(msg.contains(expect), "{msg}");
    }
}

#[test]
fn an_explicit_shared_reference_cannot_mutate_the_collection() {
    let msg =
        error("#[contractimpl] impl Test{pub fn run(v:Vec<u32>)->Option<u32>{ (&v).pop_front() }}");
    assert!(
        msg.contains("bind the collection to a mutable local"),
        "{msg}"
    );
}

#[test]
fn an_explicit_mutable_reference_updates_the_original() {
    model("#[contractimpl] impl Test {pub fn run(v:Vec<u32>)->Vec<u32> reads{} ensures{result.len()==v.len()+1} { let mut copy=v; (&mut copy).push_back(7);copy }}");
}

#[test]
fn sdk_iteration_counts_convertible_u32_and_u64_payloads_only() {
    for ty in ["u32", "u64"] {
        model(&format!(
            r#"#[contractimpl] impl Test {{
            pub fn accepted(xs:Vec<{ty}>) -> u32
                reads {{}}
                requires {{xs.len() <= 4}}
                ensures {{ result <= 4 }}
            {{
                assert!(xs.len() <= 4);
                let n=#[bounded(4)] xs.try_iter().filter_map(|r| r.ok()).count();
                n as u32
            }}
        }}"#
        ));
    }
}
