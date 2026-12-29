//! Confirm the receiver at each call site. Source identifiers alone cannot
//! distinguish Prng::shuffle from Vec::shuffle. Textual MIR is intentionally
//! tied to the test toolchain. A new format must fail the inventory check.
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub(super) type Calls = BTreeMap<String, BTreeSet<String>>;

pub(super) fn read(dir: &Path, pair: &str) -> Calls {
    let file = dir.join(format!("{pair}.mir"));
    let data = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    collect(&data)
}

fn collect(data: &str) -> Calls {
    let mut calls = Calls::new();
    let mut current = None;
    let mut tokens = BTreeSet::new();
    let mut views = BTreeMap::new();
    for line in data.lines() {
        if line.starts_with("fn <impl at ") {
            tokens.clear();
            views.clear();
            // The SDK also expands the trait into client wrappers. Only
            // inspect the first (guest) definition of each entry point.
            let name = line.split_once(">::").unwrap().1.split_once('(').unwrap().0;
            let name = name.strip_prefix("r#").unwrap_or(name);
            current = if !line.contains("Client<'") && !calls.contains_key(name) {
                calls.insert(name.into(), BTreeSet::new());
                Some(name)
            } else {
                None
            };
        } else if line.starts_with('}') {
            current = None;
        } else if let Some(entry) = current {
            if let Some(binding) = line.trim().strip_prefix("let ") {
                if let Some((local, ty)) = binding.split_once(": ") {
                    let slot = local.split_whitespace().last().unwrap();
                    if let Some(t) = ty.strip_prefix("&mut ").or_else(|| ty.strip_prefix('&')) {
                        if t.starts_with('[')
                            && t.ends_with("];")
                            && !t[..t.len() - 1].contains(';')
                        {
                            views.insert(slot, "slice");
                        }
                    }
                    if ty
                        .trim_start_matches('&')
                        .starts_with("soroban_sdk::token::TokenClient<'")
                    {
                        tokens.insert(local.split_whitespace().last().unwrap());
                    }
                }
            } else if let Some((_, metadata)) = line.split_once(" = PtrMetadata(") {
                // rustc lowers slice.len() to a metadata read. Do not
                // count it for arrays, trait objects or other fat pointers.
                if let Some(slot) = metadata
                    .strip_suffix(");")
                    .and_then(|x| x.split_whitespace().last())
                {
                    if let Some(receiver) = views.get(slot) {
                        calls
                            .get_mut(entry)
                            .unwrap()
                            .insert(format!("{receiver}.len"));
                    }
                }
            } else if let Some(name) = method(line) {
                let name = resolve_client(line, name, &tokens);
                calls.get_mut(entry).unwrap().insert(name);
            }
        }
    }
    calls
}

// The SDK re-exports TokenClient as Client. Rustc prints that short
// spelling at call sites. Require the real type of the constructed value
// or receiver, even when a different Client is used in this same function.
fn resolve_client(line: &str, name: String, tokens: &BTreeSet<&str>) -> String {
    let Some(method) = name.strip_prefix("Client.") else {
        return name;
    };
    let (out, call) = line.split_once(" = ").unwrap();
    let local = if method == "new" {
        Some(out.trim())
    } else {
        call.split_once('(')
            .and_then(|(_, args)| args.split([',', ')']).next())
            .and_then(|first| first.split_whitespace().last())
    };
    if local.is_some_and(|slot| tokens.contains(slot)) {
        format!("TokenClient.{method}")
    } else {
        name
    }
}

fn method(line: &str) -> Option<String> {
    let (_, rhs) = line.split_once(" = ")?;
    // The SDK re-exports Val, whose integer constructors are inherent
    // impls defined in a different module. Only normalize that exact impl.
    if let Some(call) = rhs.strip_prefix("soroban_env_common::num::<impl soroban_sdk::Val>::") {
        return Some(format!("Val.{}", call.split_once('(')?.0));
    }
    if let Some(call) = rhs.strip_prefix("alloc::str::<impl str>::") {
        return Some(format!("alloc::str.{}", call.split([':', '(']).next()?));
    }
    if let Some((_, call)) = rhs
        .strip_prefix("alloc::slice::<impl [")
        .and_then(|tail| tail.split_once("]>::"))
    {
        return Some(format!("alloc::slice.{}", call.split([':', '(']).next()?));
    }
    // Box<dyn Any>::downcast is printed with its defining module.
    if rhs
        .strip_prefix("boxed::convert::<impl Box<(dyn Any + 'static)>>::downcast::<")
        .is_some()
    {
        return Some("Box.downcast".into());
    }
    let core = rhs.strip_prefix("core::").unwrap_or(rhs);
    if let Some(call) = core.strip_prefix("char::methods::<impl char>::") {
        return Some(format!("char.{}", call.split([':', '(']).next()?));
    }
    if let Some((_, call)) = core
        .strip_prefix("<[MaybeUninit<")
        .and_then(|t| t.split_once(">]>::"))
    {
        let name = call.split_once('(')?.0;
        if matches!(name, "write_copy_of_slice" | "write_clone_of_slice") {
            return Some(format!("slice.{name}"));
        }
    }
    for prefix in ["slice::", "slice::ascii::", "str::lossy::"] {
        if let Some(t) = core
            .strip_prefix(prefix)
            .and_then(|s| s.strip_prefix("<impl ["))
        {
            if let Some((_, call)) = t.split_once("]>::") {
                let name = call.split([':', '(']).next()?;
                return Some(format!("slice.{name}"));
            }
        }
    }
    // Ignore generic arguments, including nested collections, array types
    // and units such as deploy_contract::<()>. Stop at the actual call.
    let mut path = String::new();
    let mut depth = 0;
    for (i, c) in rhs.char_indices() {
        match c {
            '>' if rhs[..i].ends_with('-') => continue,
            '<' => depth += 1,
            '>' if depth > 0 => {
                // A UFCS call carries a qualified receiver. Read the
                // outer trait before throwing away type arguments.
                if depth == 1 && path.is_empty() && rhs.starts_with('<') {
                    if let Some((
                        _,
                        name @ ("Iterator" | "DoubleEndedIterator" | "ExactSizeIterator"),
                    )) = rhs[..i].rsplit_once(" as ")
                    {
                        path.push_str(name);
                    }
                }
                depth -= 1;
            }
            _ if depth != 0 => {}
            '(' => {
                let mut names = path.rsplit("::").filter(|part| !part.is_empty());
                let method = names.next()?;
                let mut receiver = names.next()?;
                if receiver == "Vec" && rhs.starts_with("alloc::vec::Vec::") {
                    receiver = "alloc::vec::Vec";
                } else if receiver == "String" && rhs.starts_with("alloc::string::String::") {
                    receiver = "alloc::string::String";
                }
                if matches!(receiver, "Entry" | "OccupiedEntry" | "VacantEntry")
                    && rhs.starts_with("alloc::collections::btree_map::")
                {
                    return Some(format!(
                        "alloc::collections::btree_map::{receiver}.{method}"
                    ));
                }
                if receiver == "PeekMut"
                    && rhs.starts_with("alloc::collections::binary_heap::PeekMut::")
                {
                    receiver = "alloc::collections::binary_heap::PeekMut";
                }
                return Some(format!("{receiver}.{method}"));
            }
            _ => path.push(c),
        }
    }
    None
}

#[test]
fn identical_names_on_different_receivers_cannot_cover_each_other() {
    let calls = collect("fn <impl at list/lib.rs:2:1: 2:11>::mix(_1: u32) {\n    _2 = soroban_sdk::Vec::<u32>::shuffle(move _1) -> [return: bb2, unwind unreachable];\n}");
    assert!(calls["mix"].contains("Vec.shuffle"));
    assert!(!calls["mix"].contains("Prng.shuffle"));
}

#[test]
fn nested_type_arguments_cannot_supply_a_false_receiver() {
    assert_eq!(
        method("_4 = soroban_sdk::Vec::<Map<u32, BytesN<32>>>::get(copy _3) -> bb3;").as_deref(),
        Some("Vec.get")
    );
}

#[test]
fn a_function_pointer_return_arrow_does_not_end_the_outer_generic_arguments() {
    assert_eq!(
        method("_5 = core::option::Option::<u32>::ok_or_else::<E, fn() -> E {missing}>(move _1, missing) -> bb1;").as_deref(),
        Some("Option.ok_or_else")
    );
}

#[test]
fn unit_arguments_are_part_of_the_type() {
    assert_eq!(
        method("_4 = DeployerWithAddress::deploy_contract::<()>(move _2) -> bb1;").as_deref(),
        Some("DeployerWithAddress.deploy_contract")
    );
}

#[test]
fn generated_clients_cannot_supply_a_missing_guest_call() {
    let calls = collect("fn <impl at list/lib.rs:1:1: 1:11>::mix(_1: &ListsClient<'_>) {\n    _2 = Prng::shuffle(move _1) -> [return: bb2, unwind unreachable];\n}");
    assert!(calls.is_empty());
}

#[test]
fn an_unrelated_client_next_to_a_token_client_is_not_a_token_witness() {
    let calls = collect(
        "fn <impl at list/lib.rs:2:1: 2:11>::mix(_1: u32) {
    let _2: soroban_sdk::token::TokenClient<'_>;
    let mut _3: &soroban_sdk::token::TokenClient<'_>;
    let mut _4: &example::Client<'_>;
    _2 = Client::<'_>::new(move _5, move _6) -> bb1;
    _7 = Client::<'_>::balance(move _3, move _8) -> bb2;
    _9 = Client::<'_>::allowance(move _4, move _8, move _8) -> bb3;
}",
    );
    assert!(calls["mix"].contains("TokenClient.new"));
    assert!(calls["mix"].contains("TokenClient.balance"));
    assert!(!calls["mix"].contains("TokenClient.allowance"));
}

#[test]
fn only_the_sdk_val_implementation_supplies_integer_constructors() {
    let call = "_2 = soroban_env_common::num::<impl soroban_sdk::Val>::from_i32(move _1) -> bb1;";
    assert_eq!(method(call).as_deref(), Some("Val.from_i32"));
    assert_ne!(
        method(&call.replace("soroban_sdk", "other")).as_deref(),
        Some("Val.from_i32")
    );
}

#[test]
fn iterator_terminal_receivers_come_from_the_outer_trait() {
    assert_eq!(
        method(
            "_1 = <Map<X, fn() -> Y> as Iterator>::min_by_key::<u32, F>(move _4, copy _8) -> bb3;"
        )
        .as_deref(),
        Some("Iterator.min_by_key")
    );
    assert_eq!(
        method("_1 = <Rev<I> as DoubleEndedIterator>::next_back(copy _4) -> bb2;").as_deref(),
        Some("DoubleEndedIterator.next_back")
    );
    assert_ne!(
        method("_2 = <T<<R as Iterator>::Item> as Other>::next(move _5) -> bb4;").as_deref(),
        Some("Iterator.next")
    );
    assert_ne!(
        method("_2 = <X as app::Iterator>::next(move _5) -> bb4;").as_deref(),
        Some("Iterator.next")
    );
}

#[test]
fn length_metadata_is_counted_only_for_a_resolved_slice() {
    let copy = "_6 = <[MaybeUninit<u32>]>::write_copy_of_slice(move _7, move _9) -> bb3;";
    assert_eq!(method(copy).as_deref(), Some("slice.write_copy_of_slice"));
    assert_ne!(
        method(&copy.replace("MaybeUninit", "Other")).as_deref(),
        Some("slice.write_copy_of_slice")
    );
    let chunks = "_11 = str::lossy::<impl [u8]>::utf8_chunks(move _4) -> bb3;";
    assert_eq!(method(chunks).as_deref(), Some("slice.utf8_chunks"));
    assert_ne!(
        method(&chunks.replace("str::", "fake::")).as_deref(),
        Some("slice.utf8_chunks")
    );
    for (ty, yes) in [
        ("&mut [u32]", true),
        ("&[u8]", true),
        ("&[u8; 32]", false),
        ("&str", false),
        ("&dyn Display", false),
    ] {
        let calls = collect(&format!(
            "fn <impl at a:1:1: 1:2>::width(_1:u32) {{
            let mut _4: {ty};
            _2 = PtrMetadata(copy _4);
        }}\n}}"
        ));
        assert_eq!(calls["width"].contains("slice.len"), yes);
    }
    assert_eq!(
        method("_1 = slice::ascii::<impl [u8]>::escape_ascii(move _5) -> bb3;").as_deref(),
        Some("slice.escape_ascii")
    );
    assert_ne!(
        method("_1 = other::ascii::<impl [u8]>::escape_ascii(move _5) -> bb3;").as_deref(),
        Some("slice.escape_ascii")
    );
}

#[test]
fn unicode_methods_need_the_primitive_receiver() {
    let line = "_6 = char::methods::<impl char>::decode_utf16::<[u16; 3]>(move _9) -> bb3;";
    assert_eq!(method(line).as_deref(), Some("char.decode_utf16"));
    for other in [
        line.replace("impl char", "impl Custom"),
        line.replace("char::methods", "other::methods"),
    ] {
        assert_ne!(method(&other).as_deref(), Some("char.decode_utf16"));
    }
}

#[test]
fn allocation_and_sdk_methods_are_not_interchangeable() {
    let label =
        "_4 = alloc::str::<impl str>::replace::<char>(move _5, const 'a', const \"b\") -> bb1;";
    assert_eq!(method(label).as_deref(), Some("alloc::str.replace"));
    assert_ne!(
        method(&label.replace("alloc::", "fake::")).as_deref(),
        Some("alloc::str.replace")
    );
    let rust = "_3 = alloc::vec::Vec::<(u8, Option<i32>)>::append(move _4,move _5) -> bb1;";
    assert_eq!(method(rust).as_deref(), Some("alloc::vec::Vec.append"));
    assert_eq!(
        method(&rust.replace("alloc::vec", "soroban_sdk")).as_deref(),
        Some("Vec.append")
    );
    let text = "_3 = alloc::string::String::len(move _4) -> bb1;";
    assert_eq!(method(text).as_deref(), Some("alloc::string::String.len"));
    assert_eq!(
        method(&text.replace("alloc::string", "soroban_sdk")).as_deref(),
        Some("String.len")
    );
}

#[test]
fn only_matching_alloc_impls_supply_slice_entry_guard_and_downcast_methods() {
    for (owner, name, expected) in [
        (
            "alloc::slice::<impl [[u32; 2]]>",
            "join::<&u32>",
            "alloc::slice.join",
        ),
        (
            "alloc::collections::btree_map::Entry::<'_, u32, u32>",
            "or_insert",
            "alloc::collections::btree_map::Entry.or_insert",
        ),
        (
            "alloc::collections::binary_heap::PeekMut::<'_, u32>",
            "pop",
            "alloc::collections::binary_heap::PeekMut.pop",
        ),
        (
            "boxed::convert::<impl Box<(dyn Any + 'static)>>",
            "downcast::<u32>",
            "Box.downcast",
        ),
    ] {
        let line = format!("_7 = {owner}::{name}(move _1) -> bb3;");
        assert_eq!(method(&line).as_deref(), Some(expected));
        let wrong = format!("_7 = other::{owner}::{name}(move _1) -> bb3;");
        assert_ne!(method(&wrong).as_deref(), Some(expected));
    }
}

#[test]
fn raw_guest_identifiers_use_the_exported_name() {
    let calls = collect(
        r#"fn <impl at lib.rs:7:1: 7:12>::r#match(_1: u32) -> u32 {
    _0 = u32::count_ones(copy _1) -> bb1;
}"#,
    );
    assert!(calls["match"].contains("u32.count_ones"));
}
