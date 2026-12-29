//! Compare every value receiver in the pinned guest catalog against its
//! existing SDK dot-call lowering. This is a codegen comparison. The catalog
//! and the paired guests separately exercise the underlying SDK methods.
use super::qualified::compare;
use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;

#[test]
fn pinned_value_methods_lower_identically_with_an_explicit_receiver() {
    let mut checked = std::collections::BTreeSet::new();
    let mut failures = Vec::new();
    for entry in include_str!("../../parity/catalog.txt")
        .lines()
        .chain(include_str!("../../parity/generated.txt").lines())
    {
        let (key, witness) = entry.split_once('\t').unwrap();
        let (owner, name) = key.split_once('.').unwrap();
        if name.starts_with("from_")
            || name.starts_with("can_represent_")
            || matches!(name, "new" | "max_value" | "min_value")
        {
            continue;
        }
        let (ty, input) = match owner {
            "Vec" if name == "concat" => ("Vec<Vec<u32>>", "raw"),
            "Vec" => ("Vec<u32>", "raw"),
            "Map" => ("Map<u32,u32>", "raw"),
            "BytesN" => ("BytesN<4>", "raw"),
            "Hash" => ("Bytes", "e.crypto().sha256(&raw)"),
            "AddressPayload" => ("Address", "raw.to_payload().unwrap()"),
            "Address" | "Bytes" | "Duration" | "I256" | "MuxedAddress" | "String" | "Symbol"
            | "Timepoint" | "U256" | "Val" | "Bls12381Fp" | "Bls12381Fp2" | "Bls12381Fr"
            | "Bls12381G1Affine" | "Bls12381G2Affine" | "Bn254Fp" | "Bn254Fr" | "Bn254G1Affine"
            | "Bn254G2Affine" => (owner, "raw"),
            _ => continue,
        };
        assert!(witness.contains('.'), "missing paired witness for {key}");
        assert!(checked.insert(key), "duplicate catalog entry {key}");
        let bytes = matches!(owner, "Bytes" | "BytesN");
        let receiver = match name {
            "get_payload" | "get_tag" | "is_false" | "is_good" | "is_object" | "is_true"
            | "is_void" | "into_bytes" | "into_try_iter" => "x",
            "set" | "insert" | "insert_from_array" | "insert_from_slice" | "insert_from_bytes"
            | "extend_from_array" | "extend_from_slice" | "copy_from_slice" | "remove"
            | "remove_unchecked" | "append" | "push_front" | "push_back" | "shuffle" => "&mut x",
            _ if name.starts_with("pop_") || name.starts_with("try_pop_") => "&mut x",
            _ => "&x",
        };
        let arguments = match name {
            "push_front" | "push_back" if bytes => "7u8",
            "contains" | "contains_key" | "get" | "get_unchecked" | "try_get"
            | "try_get_unchecked" | "remove" | "remove_unchecked" | "push_front" | "push_back"
            | "first_index_of" | "last_index_of" | "binary_search" | "shl" | "shr"
            | "checked_shl" | "checked_shr" => "0u32",
            "set" | "insert" if bytes => "0u32,7u8",
            "set" | "insert" => "0u32,7u32",
            "insert_from_bytes" => "0u32,Bytes::new(&e)",
            "insert_from_array" | "insert_from_slice" | "copy_from_slice" => "0u32,&[7u8]",
            "copy_into_slice" => "&mut out",
            "extend_from_array" | "extend_from_slice" if bytes => "&[7u8]",
            "extend_from_array" => "[7u32]",
            "extend_from_slice" => "&[7u32]",
            "append" if bytes => "&Bytes::new(&e)",
            "append" => "&Vec::from_array(&e,[7u32])",
            "slice" => "0u32..1u32",
            "require_auth_for_args" => "Vec::<Val>::new(&e)",
            "to_address" => "&e",
            "pow" if owner.ends_with("Fr") => "3u64",
            "pow" | "checked_pow" => "3u32",
            "add" | "sub" | "mul" | "div" | "rem_euclid" | "checked_add" | "checked_sub"
            | "checked_mul" | "checked_div" | "checked_rem_euclid" | "shallow_eq" => "&x",
            _ => "",
        };
        let suffix = match name {
            // Hash::to_bytes can reuse the input handle. Read a byte
            // so deleting the whole expression still changes the Wasm.
            "to_bytes" if owner == "Hash" => ".get(0)",
            "env" => ".ledger().sequence()",
            "iter" | "try_iter" | "into_try_iter" => ".next()",
            "executable" => ".is_some()",
            _ => "",
        };
        let generics = if name == "to_buffer" { "::<4>" } else { "" };
        let source = |expr: &str| {
            format!(
                r#"
            use soroban_sdk::{{address_payload::AddressPayload,crypto::{{Hash,bn254::*,bls12_381::*}}}};
            #[contractimpl] impl Test {{
                pub fn inspect(e:Env,raw:{ty}) {{
                    let mut x={input};
                    let mut wrong=false;
                    let mut out=[0u8;4];
                    let _={expr};
                }}
            }}"#
            )
        };
        let call = |arg: &str| format!("{owner}::{name}{generics}({arg},{arguments}){suffix}");
        if let Err(err) = compare(
            source,
            &format!("x.{name}{generics}({arguments}){suffix}"),
            &call(receiver),
            &call(&receiver.replace('x', "wrong")),
        ) {
            failures.push(format!("{key}: {err}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert_eq!(checked.len(), 276);
}

#[test]
fn qualified_mutations_keep_the_original_place_and_shared_receiver() {
    let source = r#"
        use soroban_sdk::Vec as List;
        type Words=List<u32>;
        #[contractimpl] impl Test {
            pub fn edit(e:Env,n:u32)->(u32,u32,u32)
                ensures { result.0 == n && result.1 == 3 && result.2 == 1 }
            {
                let mut xs = List::from_array(&e, [1u32]);
                let alias = &mut xs;
                Words::push_back(alias,n);
                <List<u32>>::extend_from_array::<1>(alias,[9u32]);
                let shared = &xs;
                let item = List::get(shared, 1).unwrap();
                let mut other = 0u32;
                let len = List::len(&{other += 1; xs.clone()});
                (item, len, other)
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("result.2 == 1", "result.2 == 2")).contains("ensures"));
}

#[test]
fn iterator_sources_are_checked_before_their_adapters() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn read(e:Env)->(u32,u32,u32)
                ensures { result.0 == 3 && result.1 == 19 && result.2 == 19 }
            {
                let xs = Vec::from_array(&e,[3u32,7,19]);
                let head = Vec::iter(&xs).next().unwrap();
                let last = Vec::<u32>::try_iter(&xs).unwrapped().next_back().unwrap();
                let mut owned = Vec::into_try_iter(xs).unwrapped();
                (head,last,owned.next_back().unwrap())
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("result.2 == 19", "result.2 == 7")).contains("ensures"));
    for bad in ["Map::iter(&xs)", "Vec::<i32>::iter(&xs)", "Vec::iter(xs)"] {
        assert!(compile_unverified(&contract(&source.replace("Vec::iter(&xs)", bad))).is_err());
    }
}

#[test]
fn qualified_services_can_recover_the_environment_from_a_value() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn inspect(e:Env,a:Address, bs:&Bytes) -> (Address,u32,u32)
                ensures { result.0 == e.current_contract_address() && result.1 == e.ledger().sequence() && result.2 == bs.len() }
            {
                let current=Env::current_contract_address(Address::env(&a));
                let time=Bytes::env(bs).ledger().sequence();
                (current,time,Bytes::len(bs))
            }
        }"#;
    model(source);
    assert!(rejected(&source.replace("result.1 ==", "result.1 !=")).contains("ensures"));
}

#[test]
fn fixed_widths_and_array_lengths_are_part_of_the_call() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn join(e:Env) -> Bytes {
                let mut out = Bytes::new(&e);
                Bytes::extend_from_array::<2>(&mut out, &[1u8,2]);
                Bytes::extend_from_array::<3>(&mut out, &[3u8;3]);
                let literal=[4u8,5];
                Bytes::insert_from_array::<2>(&mut out, 0, &literal);
                out
            }
        }"#;
    compile_unverified(&contract(source)).unwrap();
    for bad in ["::<1>", "::<bool>", "::<1, 2>"] {
        let message = error(&source.replace("::<3>", bad));
        assert!(message.contains("matching array length"), "{message}");
    }
    let message = error(&source.replace("&[3u8;3]", r#"b"ab""#));
    assert!(message.contains("matching array length"), "{message}");
}

#[test]
fn explicit_array_updates_keep_mutation_order_and_width_in_both_spellings() {
    let body = r#"
        const COUNT:usize = 2;
        #[contractimpl] impl Test {
            pub fn patch(e:Env, n:u32)->(Bytes, Vec<u32>, u32)
                ensures { result.0.len() == 4 && result.1.len() == 2 && result.2 == 3 }
            {
                let mut calls = 0u32;
                let mut bytes = Bytes::new(&e);
                let mut items = Vec::<u32>::new(&e);
                bytes.extend_from_array::<COUNT>(b"ab");
                bytes.insert_from_array::<2>({calls+=1;1}, &[{calls+=1;3u8},4u8]);
                items.extend_from_array::<_>([{calls+=1;n},n]);
                (bytes, items, calls)
            }
        }"#;
    let ufcs = body
        .replace(
            "bytes.extend_from_array::<COUNT>(",
            "Bytes::extend_from_array::<COUNT>(&mut bytes,",
        )
        .replace(
            "bytes.insert_from_array::<2>(",
            "Bytes::insert_from_array::<2>(&mut bytes,",
        )
        .replace(
            "items.extend_from_array::<_>(",
            "Vec::<u32>::extend_from_array::<2>(&mut items,",
        );
    let emit = |source: &str| compile_unverified(&contract(source)).unwrap().wasm;
    assert_eq!(emit(body), emit(&ufcs));
    model(body);
    assert!(rejected(&body.replace("result.2 == 3", "result.2 == 2")).contains("ensures"));
}

#[test]
fn generic_array_updates_deliberately_exclude_slice_methods_and_other_owners() {
    for (expression, expected) in [
        (
            "bytes.extend_from_array::<3>(&[1,2])",
            "matching array length",
        ),
        (
            "bytes.insert_from_array::<0>(0,&[1u8;2])",
            "matching array length",
        ),
        ("items.extend_from_array::<2>([n])", "matching array length"),
        ("items.extend_from_array::<2>(&[n,n])", "by value"),
        ("bytes.extend_from_array::<2>([1,2])", "borrow"),
        ("bytes.insert_from_array::<2>(0)", "expects"),
        ("items.extend_from_array::<2>([true,false])", "expected"),
        ("items.insert_from_array::<1>(0,[n])", "takes no SDK type"),
        ("bytes.append::<2>(&other)", "takes no SDK type"),
        ("bytes.copy_from_slice::<2>(0,&[1,2])", "takes no SDK type"),
        ("other.extend_from_array::<2>(&[3,4])", "mutable local"),
    ] {
        let source = format!(
            r#"
            #[contractimpl] impl Test {{
                pub fn patch(e:Env, n:u32, other:Bytes) {{
                    let mut bytes = Bytes::new(&e);
                    let mut items = Vec::<u32>::new(&e);
                    {expression};
                }}
            }}"#
        );
        let reason = error(&source);
        assert!(reason.contains(expected), "{expression}: {reason}");
    }
}

#[test]
fn a_caller_cannot_change_an_owners_type_by_qualifying_the_method() {
    for (call, diagnostic) in [
        ("Vec::len(xs)", "&self"),
        ("Vec::len(&mut xs)", "mutable local"),
        ("Vec::push_back(&xs,1u32)", "&mut self"),
        ("Vec::push_back(&mut xs,1u32)", "mutable local"),
        ("Vec::push_back(&mut xs.clone(),1u32)", "bind the receiver"),
        ("Vec::push_back(&mut xs)", "expects 2 arguments"),
        ("Vec::len::<u32>(&xs)", "takes no method type arguments"),
        ("Val::is_void(&v)", "expected self"),
        ("Vec::<i32>::get(&xs,0)", "wrong SDK receiver"),
        ("Map::<u32,i32>::len(&m)", "wrong SDK receiver"),
        ("BytesN::<8>::len(&b)", "wrong SDK receiver"),
        ("BytesN::len(&xs)", "wrong SDK receiver"),
        ("Bytes::len(&b)", "wrong SDK receiver"),
        ("Vec::len(&m)", "wrong SDK receiver"),
        (
            "Address::exists(&e.ledger().sequence())",
            "wrong SDK receiver",
        ),
        ("Hash::to_bytes(&b)", "wrong SDK receiver"),
    ] {
        let source = format!(
            r#"use soroban_sdk::crypto::Hash;
            #[contractimpl] impl Test {{
                pub fn bad(e:Env,v:Val,b:BytesN<32>,xs:Vec<u32>,m:Map<u32,u32>) {{
                    let _={call};
                }}
            }}"#
        );
        let message = error(&source);
        assert!(message.contains(diagnostic), "{call}: {message}");
    }
}

#[test]
fn digest_provenance_survives_only_the_matching_qualified_accessor() {
    let body = r#"use soroban_sdk::crypto::Hash;
        #[contractimpl] impl Test {
            pub fn read(e:Env, bytes:Bytes) -> BytesN<32> {
                let d=e.crypto().sha256(&bytes);
                Hash::<32>::to_bytes(&d)
            }
        }"#;
    compile_unverified(&contract(body)).unwrap();
    for bad in ["BytesN::<32>", "Hash::<64>"] {
        let msg = error(&body.replace("Hash::<32>", bad));
        assert!(msg.contains("wrong SDK receiver"), "{msg}");
    }
}
