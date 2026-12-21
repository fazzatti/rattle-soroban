//! The syntax accepted by the contract front end, including the places
//! where our release behavior differs from ordinary Rust. No code execution.
use crate::sdk;

pub type Help = (&'static str, &'static str, &'static str);

pub const INNER: &[Help] = &[
    ("dialect", "#![dialect(Rust)]", "Select Rattle’s Rust syntax for this source file. Pair it with `#![soroban]` for SDK-style contracts."),
    ("soroban", "#![soroban]", "Enable the typed Soroban contract dialect and its verification clauses."),
    ("no_std", "#![no_std]", "Use the compact header for the Soroban dialect. The contract has no Rust standard library or operating system."),
];

pub const ATTRIBUTES: &[Help] = &[
    ("contract", "#[contract]", "Declare the unit struct that represents the contract. Put public entry points in a `#[contractimpl]` block."),
    ("contractimpl", "#[contractimpl]", "Expose the public methods of this implementation as Soroban entry points. The optional first `Env` parameter stays out of the public interface."),
    ("contracttype", "#[contracttype]", "Describe a record, tuple struct or enum that the contract can encode as a Soroban value."),
    ("contractevent", "#[contractevent]", "Declare a contract event. Mark indexed fields with `#[topic]` and publish a value with `.publish(&env)`."),
    ("contracterror", "#[contracterror]", "Define the numeric contract error codes that callers can handle. Give each variant a distinct discriminant."),
    ("contractclient", "#[contractclient(name = \"Client\")]", "Generate a typed client for the methods in a contract trait. Construct it with the environment and target address."),
    ("contractinterface", "#[contractinterface]", "Require the public implementation to match the declared method names, arguments and return types."),
    ("topic", "#[topic]", "Encode this field as an indexed event topic. Other fields form the event data."),
    ("derive", "#[derive(Clone, Eq, PartialEq)]", "List supported traits for this declaration. Rattle recognizes a fixed set of derives and does not run Rust procedural macros."),
    ("repr", "#[repr(u32)]", "Choose unsigned 32-bit discriminants for numbered enum variants."),
    ("instance", "#[instance]", "Rattle shorthand for a storage entry that shares the contract instance lifetime."),
    ("persistent", "#[persistent]", "Rattle shorthand for a persistent entry. Each key can be restored if it expires."),
    ("temporary", "#[temporary]", "Rattle shorthand for a temporary entry. Expired values cannot be restored."),
    ("executable_ref", "#[executable_ref]", "Declare executable reference storage with string tags and 32-byte Wasm hashes."),
    ("view", "#[view]", "Allow a read-only helper in a specification. It may read state and compute values without side effects."),
    ("bounded", "#[bounded(n)]", "Give the verifier a finite iteration bound. The contract must respect it on every relevant path."),
    ("total", "#[total]", "Mark a numeric Rattle function for verification across its declared input domain."),
];

pub const KEYWORDS: &[Help] = &[
    ("conditions", "conditions name(value: T) { … }", "Name a file-local group of proof clauses. Use `apply { name(argument) }` between a method signature and its body."),
    ("pub", "pub", "Make this item public. Public methods in the contract implementation become entry points."),
    ("fn", "fn name(args) -> T", "Declare a function. Verification clauses go after its signature and before its body."),
    ("let", "let name: T = value;", "Bind a local value. Add a type annotation when the expression alone cannot determine its type."),
    ("mut", "let mut name = value;", "Make a local binding mutable so it can be reassigned or changed by a collection operation."),
    ("impl", "impl Contract", "Group associated functions for a type. Use `Self::method` to call another method in the implementation."),
    ("struct", "struct Name", "Declare a type with named fields, tuple fields or no fields."),
    ("enum", "enum Name", "Declare a set of variants. Contract enums use integer codes or tagged values."),
    ("trait", "trait Name", "Declare the method signatures for a contract client or interface."),
    ("type", "type Name = T;", "Give a concrete type another name. An alias preserves its storage and interface encoding."),
    ("if", "if condition { … } else { … }", "Evaluate the selected branch of a boolean condition. Both value-producing branches must agree on their type."),
    ("else", "else { … }", "Handle the other branch of a condition or a pattern that did not match."),
    ("match", "match value { … }", "Select a branch by pattern. Cover the possible cases or include a final wildcard."),
    ("return", "return value;", "Exit this function with a value of the declared return type."),
    ("for", "for item in collection", "Iterate over a supported collection or range. Add a bound when a proof needs one."),
    ("in", "for item in collection", "Select the collection or range whose elements are bound by the loop."),
    ("while", "while condition { … }", "Repeat while the condition holds. Use `#[bounded(n)]` when verifying the loop."),
    ("use", "use soroban_sdk::{Env, Address};", "Bring supported Soroban names into scope. Rattle does not load arbitrary Rust crates."),
    ("const", "const NAME: T = value;", "Declare a typed constant. A symbol used for storage keeps its literal wire name."),
    ("static", "#[instance] static Name: T;", "Declare a Rattle storage slot with an explicit lifetime attribute."),
    ("as", "value as T", "Cast a primitive integer. Narrowing discards high bits. Use a checked conversion if loss would be an error."),
];

pub const MACROS: &[Help] = &[
    ("symbol_short", "symbol_short!(literal) -> Symbol", "Create a symbol from a literal of up to nine characters. Use `Symbol::new` for longer names."),
    ("symbol", "symbol!(literal) -> Symbol", "Rattle shorthand for a literal Soroban symbol."),
    ("assert_with_error", "assert_with_error!(env, condition, error)", "Fail with the supplied contract error if the condition is false. The check runs in release builds."),
    ("panic_with_error", "panic_with_error!(env, error)", "Abort the invocation with the supplied contract error."),
    ("vec", "vec![env, values…] -> Vec<T>", "Build a Soroban vector. Its elements share one type."),
    ("map", "map![env, (key, value)…] -> Map<K, V>", "Build a Soroban map from key and value pairs. The last value for a repeated key wins."),
    ("bytes", "bytes![env, bytes…] -> Bytes", "Create a variable-length byte sequence. Hex literals preserve leading zero bytes."),
    ("bytesn", "bytesn![env, bytes…] -> BytesN<N>", "Create a fixed-length byte sequence. The byte count is part of its type."),
    ("contractmeta", "contractmeta!(key = \"name\", val = \"value\")", "Add a literal metadata entry to the contract’s `contractmetav0` section."),
    ("log", "log!(env, message, values…)", "Log a debug event. Rattle type-checks the arguments without evaluating them in a release build."),
    ("matches", "matches!(value, pattern) -> bool", "Test whether a value matches a supported pattern without binding a result."),
    ("assert", "assert!(condition, message)", "Abort when the condition is false. A message is optional and must be a literal."),
    ("assert_eq", "assert_eq!(left, right)", "Abort if the two values are different. This check stays active in release builds."),
    ("assert_ne", "assert_ne!(left, right)", "Abort if the two values are equal. This check stays active in release builds."),
    ("panic", "panic!(message)", "Abort the invocation. An optional message must be a literal."),
    ("debug_assert", "debug_assert!(condition)", "Type-check the condition without evaluating it in a release build."),
    ("debug_assert_eq", "debug_assert_eq!(left, right)", "Type-check this equality assertion without evaluating either argument in a release build."),
    ("debug_assert_ne", "debug_assert_ne!(left, right)", "Type-check this inequality assertion without evaluating either argument in a release build."),
    ("ensure", "ensure!(condition, error)", "Rattle guard that fails with the supplied error when the condition is false."),
    ("require", "require!(condition, error)", "Check a condition at runtime. The `requires` proof clause alone adds no guard."),
    ("fail", "fail!(error)", "Rattle shorthand for aborting with a contract error."),
];

pub const VALUES: &[Help] = &[
    ("true", "true: bool", "The boolean value true."),
    ("false", "false: bool", "The boolean value false."),
    ("None", "Option::None", "An absent value. Soroban encodes absence as void."),
    ("Some", "Option::Some(value: T) -> Option<T>", "Wrap a present value. Soroban reserves void for `None`."),
    ("Ok", "Result::Ok(value: T) -> Result<T, E>", "Return a successful result with a value of type `T`."),
    ("Err", "Result::Err(error: E) -> Result<T, E>", "Return a failure with an error of type `E`. Returning an error across the contract boundary rolls back the invocation."),
];

pub const DERIVES: &[Help] = &[
    ("Clone", "trait Clone", "Produce a separate value with `clone()`. A collection clone preserves its previous contents when one copy changes."),
    ("Copy", "trait Copy", "Allow a value to be copied implicitly when used by value."),
    ("Default", "trait Default", "Supply a default value. Contract records require a supported default for every field."),
    ("Eq", "trait Eq: PartialEq", "Mark equality as an equivalence relation."),
    ("PartialEq", "trait PartialEq", "Describe equality and inequality comparisons for values of this type."),
    ("Debug", "trait Debug", "Rust’s debug representation trait. This derive adds no runtime formatting to Rattle contracts."),
    ("Ord", "trait Ord", "Provide a total ordering for comparisons."),
    ("PartialOrd", "trait PartialOrd", "Describe how two values of this type can be compared."),
    ("Hash", "trait Hash", "Derive Rust hashing behavior for the value. This is separate from SDK hash bytes."),
];

pub const TRAITS: &[Help] = &[
    ("TryFromVal", "trait TryFromVal<E, V>", "Convert a host value to a type that can report a conversion failure."),
    ("UnwrapOptimized", "trait UnwrapOptimized", "Extract a present or successful result with unwrap_optimized. Absence or an error traps."),
    ("IntoVal", "trait IntoVal<E, V>", "Convert a value to its Soroban representation in an environment with `value.into_val(&env)`."),
    ("ToXdr", "trait ToXdr", "Serialize a supported value as Soroban XDR bytes with `value.to_xdr(&env)`."),
];

pub const SPECIAL: &[Help] = &[
    ("Rust", "dialect(Rust)", "Select the supported Rust syntax in Rattle source. The compiler generates contract Wasm directly."),
    ("Table", "Table<K, V>", "A keyed Rattle storage declaration. Each key of type `K` selects its own stored `V`."),
    ("old", "old(expression)", "The value at entry to this method."),
    ("response", "response(index)", "Refer to the result of an earlier external call declared in `calls`. The first result is `response(0)`."),
    ("instance", "instance[key]", "Look up an optional entry tied to the lifetime of the contract instance."),
    ("persistent", "persistent[key]", "Look up an optional persistent entry. An archived entry can be restored."),
    ("temporary", "temporary[key]", "Look up an optional temporary entry. Expired entries cannot be restored."),
    ("executable_refs", "executable_refs[tag]", "Look up an optional Wasm hash by executable reference tag."),
];

pub fn lookup<'a>(entries: &'a [Help], name: &str) -> Option<&'a Help> {
    entries.iter().find(|entry| entry.0 == name)
}

pub fn describe(label: &str, text: &str) -> String {
    format!("```rust\n{}\n```\n\n{text}", label.replace('`', "ˋ"))
}

pub fn type_help(name: &str) -> Option<String> {
    let ty = sdk::base(name);
    let (declaration, text, page) = match ty {
        "Option" => ("enum Option<T>", "An optional value. `Some(value)` carries a value and `None` represents absence.", "option/enum.Option.html"),
        "Result" => ("enum Result<T, E>", "A fallible value. `Ok(value)` carries success and `Err(error)` carries the error.", "result/enum.Result.html"),
        "bool" => ("bool", "A boolean value, either `true` or `false`.", "primitive.bool.html"),
        "u8" => ("u8", "An unsigned 8-bit byte. Use it in byte operations and casts. It is not a standalone Soroban interface type.", "primitive.u8.html"),
        "Error" => return Some(describe("soroban_sdk::Error", "A Soroban host or contract error. Qualify the SDK path when a contract also declares an enum named `Error`.")),
        _ if sdk::primitive(ty) => {
            let sign = if ty.starts_with('u') { "unsigned" } else { "signed" };
            return Some(format!("{}\n\n[Rust reference](https://doc.rust-lang.org/core/primitive.{ty}.html)",
                describe(ty, &format!("A{} {sign} {}-bit integer. Ordinary arithmetic in Rattle traps on overflow. Use checked operations to handle it explicitly.", if sign == "unsigned" { "n" } else { "" }, &ty[1..]))));
        }
        _ => return None,
    };
    Some(format!(
        "{}\n\n[Rust reference](https://doc.rust-lang.org/core/{page})",
        describe(declaration, text)
    ))
}

pub fn word(name: &str) -> Option<&'static Help> {
    [
        KEYWORDS, VALUES, TRAITS, DERIVES, INNER, ATTRIBUTES, SPECIAL, MACROS,
    ]
    .into_iter()
    .find_map(|table| lookup(table, name))
}

pub fn constant(ty: &str, name: &str) -> Option<String> {
    if matches!(ty, "I256" | "U256") {
        let value = match (ty, name) {
            (_, "BITS") => return Some("const BITS: u32 = 256".into()),
            ("I256", "MIN") => "-2^255",
            ("I256", "MAX") => "2^255 − 1",
            (_, "MAX") => "2^256 − 1",
            (_, "MIN") => "0",
            _ => return None,
        };
        return Some(format!("const {name}: {ty} = {value}"));
    }
    if !sdk::primitive(ty) {
        return None;
    }
    let bits = ty[1..].parse::<u32>().unwrap();
    let signed = ty.starts_with('i');
    let bound = u128::MAX >> (128 - bits + u32::from(signed));
    let value = match name {
        "MIN" if signed => format!("-{}", bound + 1),
        "MIN" => "0".into(),
        "MAX" => bound.to_string(),
        "BITS" => return Some(format!("const BITS: u32 = {bits}")),
        _ => return None,
    };
    Some(format!("const {name}: {ty} = {value}"))
}

pub fn options(owner: &str) -> &'static [Help] {
    match owner {
        "contractevent"=>&[
            ("topics","topics = [\"…\"]","Choose the fixed symbols that precede the event’s indexed fields."),
            ("data_format","data_format = \"…\"","Select `map`, `vec` or `single-value`. Single-value events need exactly one non-topic field."),
        ],
        "contractclient"=>&[
            ("name","name = \"Client\"","Choose the generated contract client’s name. An unnamed Rattle client uses the trait’s name."),
        ],
        "contractmeta"=>&[
            ("key","key = \"…\"","Name the metadata entry embedded in the contract."),
            ("val","val = \"…\"","Set the literal value of the metadata entry."),
        ],
        _=>&[],
    }
}

pub fn attribute_owner(s: &crate::source::Source, open: usize) -> &str {
    if open >= 2 && s.word(open) == "(" && s.word(open - 1) == "!" {
        s.word(open - 2)
    } else if open >= 2 && s.word(open) == "(" && s.word(open - 2) == "[" {
        s.word(open - 1)
    } else {
        ""
    }
}
