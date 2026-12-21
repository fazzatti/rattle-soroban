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
    for line in data.lines() {
        if line.starts_with("fn <impl at ") {
            tokens.clear();
            // The SDK also expands the trait into client wrappers. Only
            // inspect the first (guest) definition of each entry point.
            let name = line.split_once(">::").unwrap().1.split_once('(').unwrap().0;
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
                    if ty
                        .trim_start_matches('&')
                        .starts_with("soroban_sdk::token::TokenClient<'")
                    {
                        tokens.insert(local.split_whitespace().last().unwrap());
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
    // Ignore generic arguments, including nested collections, array types
    // and units such as deploy_contract::<()>. Stop at the actual call.
    let mut path = String::new();
    let mut depth = 0;
    for c in rhs.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth != 0 => {}
            '(' => {
                let mut names = path.rsplit("::").filter(|part| !part.is_empty());
                let method = names.next()?;
                let receiver = names.next()?;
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
