//! Supplement inferred hover signatures with the compiler's pinned library
//! references. Read only the public name and declaration columns, never the
//! example names. Unresolved chains show candidate owners, not an inferred type.
//! All reference links come from these embedded catalogs, never buffer text.
use crate::{language, navigation::markdown, sdk, symbols::Kind, Document};
use std::{collections::BTreeMap, sync::OnceLock};
mod source;
pub(crate) use source::Names;

struct Reference {
    owner: &'static str,
    text: String,
}

type Entries = BTreeMap<&'static str, Vec<Reference>>;

fn index() -> &'static Entries {
    static INDEX: OnceLock<Entries> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut entries = Entries::new();
        let version = rattle_soroban::SDK_COMPATIBILITY_VERSION;
        let sdk_url = format!("https://docs.rs/soroban-sdk/{version}/soroban_sdk");
        for (root, url, rows) in [
            ("core", "https://doc.rust-lang.org/core", include_str!("../../../compiler/tests/parity/core.tsv")),
            ("alloc", "https://doc.rust-lang.org/alloc", include_str!("../../../compiler/tests/parity/alloc.tsv")),
            ("soroban_sdk", sdk_url.as_str(), include_str!("../../../compiler/tests/parity/catalog.txt")),
            ("soroban_sdk", &sdk_url, include_str!("../../../compiler/tests/parity/generated.txt")),
            ("soroban_sdk", &sdk_url, include_str!("../../../compiler/tests/parity/legacy.tsv")),
        ] {
            for row in rows.lines() {
                let (owner, method) = row.split_once('\t').unwrap().0.split_once('.').unwrap();
                entries.entry(method).or_default().push(Reference {
                    owner,
                    text: format!("[`{root} · {owner}::{method}`]({url}/?search={owner}%3A%3A{method})")
                });
            }
        }

        for row in include_str!("../../../compiler/tests/integer_methods/methods.tsv").lines() {
            let (kind, rest) = row.split_once('\t').unwrap();
            let (name, _) = rest.split_once('\t').unwrap();
            let example = match kind { "signed" => "i32", "u8" => "u8", _ => "u32" };
            entries.entry(name).or_default().push(Reference {
                owner: "integer",
                text: format!("[`{kind} integer · {example}::{name}`](https://doc.rust-lang.org/core/primitive.{example}.html#method.{name})")
            });
        }

        for row in include_str!("../../../compiler/tests/parity/sdk-types.tsv").lines() {
            let mut columns = row.split('\t');
            let page = columns.next().unwrap();
            let variants = columns.nth(1).unwrap();
            let declaration = columns.next().unwrap();
            let ty = page.split('.').nth(1).unwrap();
            let text = format!("{}\n\n[Rust SDK {version}]({sdk_url}/{page})", language::describe(declaration,"").trim());
            entries.entry(ty).or_default().push(Reference { owner: "", text: text.clone() });
            for variant in variants.split(',').filter(|s| !s.is_empty()) {
                entries.entry(variant).or_default().push(Reference { owner: ty, text: text.clone() });
            }
        }
        for row in include_str!("../../../compiler/tests/parity/surface.tsv").lines() {
            let page = row.split_once('\t').unwrap().0;
            let (kind, item) = page.rsplit('/').next().unwrap().split_once('.').unwrap();
            let (name, suffix) = item.split_once(".html").unwrap();
            let path = page.rsplit_once('/').map_or(String::new(), |(p,_)| format!("{}::", p.replace('/',"::")));
            let (owner, key) = suffix.strip_prefix("#associatedconstant.").map_or(("", name), |key|(name,key));
            let label = if owner.is_empty() {format!("{kind} soroban_sdk::{path}{name}")} else {format!("const {owner}::{key}")};
            entries.entry(key).or_default().push(Reference {
                owner, text: format!("{}\n\n[Rust SDK {version}]({sdk_url}/{page})", language::describe(&label,"").trim())
            });
        }
        entries
    })
}

impl Document {
    pub fn reference(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        let member = i >= 2
            && ((s.word(i - 1) == "." && s.word(i - 2) != ".")
                || (s.word(i - 1) == ":" && s.word(i - 2) == ":"));
        if member {
            // A pattern, trait bound or qualified path may identify the name
            // without giving the editor an exact receiver. Preserve ambiguity.
            let local = self
                .index
                .named(name)
                .filter(|d| {
                    matches!(
                        d.kind,
                        Kind::Method
                            | Kind::Field
                            | Kind::Variant
                            | Kind::Type
                            | Kind::Const
                            | Kind::Function
                            | Kind::Struct
                            | Kind::Enum
                    )
                })
                .map(|d| {
                    let owner = d.owner.map_or("file", |p| s.word(p));
                    markdown(&format!("{}\n{}", owner, d.label), &d.doc(s))
                })
                .take(4)
                .collect::<Vec<_>>();
            if !local.is_empty() {
                return Some(format!("Local declarations\n\n{}", local.join("\n\n")));
            }
        }
        if let Some(help) = self.syntax_help(i) {
            return Some(help);
        }
        let Some(rows) = index().get(name) else {
            return self.source_reference(i);
        };
        let receiver = i.checked_sub(1).and_then(|j| self.receiver(j));
        let ty = receiver.as_ref().map_or("", |r| sdk::base(&r.ty));
        let ty = self
            .index
            .sources
            .aliases
            .get(ty)
            .map_or(ty, |&j| s.word(j));
        let exact = rows.iter().any(|row| !ty.is_empty() && row.owner == ty);
        let module = matches!(
            ty,
            "soroban_sdk"
                | "token"
                | "auth"
                | "crypto"
                | "xdr"
                | "r#const"
                | "int128_helpers"
                | "bls12_381"
                | "bn254"
                | "prng"
                | "events"
                | "iter"
                | "storage"
                | "address_payload"
        );
        let hits = rows
            .iter()
            .filter(|row| {
                if exact {
                    row.owner == ty
                } else if row.owner.is_empty() {
                    !member || (s.word(i - 1) == ":" && module)
                } else {
                    member
                }
            })
            .map(|row| row.text.as_str())
            .collect::<Vec<_>>();
        if hits.is_empty() {
            return self.source_reference(i);
        }
        let title = if exact {
            "Reference"
        } else {
            "Matching library references"
        };
        Some(format!("{title}\n\n{}", hits.join("\n\n")))
    }
}

impl Document {
    fn syntax_help(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        let item = match name {
            "Vec" if i >= 6 && s.word(i-3) == "vec" && s.word(i-6) == "alloc" => "A growable Rust vector backed by the guest allocator, separate from the Soroban host Vec.",
            "String" if i >= 6 && s.word(i-3) == "string" && s.word(i-6) == "alloc" => "An owned UTF-8 string backed by the guest allocator.",
            "core" => "The Rust core library. It supplies fundamental types, traits and operations without the standard library.",
            "ops" => "Core operator traits and range types.",
            "mem" => "Core memory utilities for moving, replacing and exchanging values.",
            "Pin" => "A pointer wrapper that protects the pinned value from being moved out through its pointer.",
            "ScErrorType" => "Soroban XDR error category, such as a contract or storage error.",
            "ScErrorCode" => "Soroban XDR error code within a host error category.",
            "alloc" => "Rust collections and owned values such as Box, String and Vec. These are distinct from Soroban host objects.",
            "array" => "Rust operations for arrays with a fixed number of elements.",
            "bytes32" => "Solidity ABI fixed-length value containing exactly 32 bytes.",
            "uint256" => "Solidity ABI unsigned 256-bit integer.",
            "decimal" if s.word(i+1) == ":" || (i > 0 && s.word(i-1) == ".") => "The number of fractional decimal places used when displaying this token.",
            _ => "",
        };
        if !item.is_empty() {
            return Some(markdown(name, item));
        }
        if let Some(open) = s.parent(i) {
            if open > 0 && s.word(open) == "{" {
                let note = match (s.word(open - 1), name) {
                    ("Int128Parts", "hi" | "lo") => "One half of the encoded 128-bit integer.",
                    ("ScNonceKey", "nonce") => "The nonce recorded for this authorization.",
                    ("TokenMetadata", "name") => {
                        "The token’s display name, stored with its decimal precision and symbol."
                    }
                    _ => "",
                };
                if !note.is_empty() {
                    return Some(markdown(&format!("{}.{}", s.word(open - 1), name), note));
                }
            }
            let item = language::attribute_owner(s, open);
            if !item.is_empty() && s.word(i + 1) == "=" {
                let description = match name {
                    "file" => "Path to the contract Wasm relative to the source file.",
                    "sha256" => "Expected SHA-256 digest of the referenced Wasm.",
                    "name" => "Choose the generated type name.",
                    "impl_only" => "Add methods to the existing generated type.",
                    "crate_path" => "Set the path to the Soroban SDK in generated code.",
                    "client_name" => "Choose a name for the generated contract client.",
                    "args_name" => "Choose a name for the generated argument builders.",
                    "spec_name" => "Choose a name for the generated specification functions.",
                    "spec_export" | "export" => "Control whether the specification is exported into the Wasm.",
                    "reason" => "Explain the intent of this lint annotation.",
                    _ if item == "format" => "Named formatting argument evaluated once and available to the format string.",
                    _ => return None,
                };
                return Some(markdown(&format!("{item}({name} = …)"), description));
            }
        }
        if i >= 3 && s.word(i - 1) == ":" && s.word(i - 2) == ":" {
            let owner = s.word(i - 3);
            let note = match (owner,name) {
                ("events", "Mint"|"MintWithAmountOnly"|"Transfer"|"TransferWithAmountOnly"|"Burn"|"Clawback"|"Approve") => "Standard token event. Publish this payload with the Soroban environment.",
                ("Error","Invalid"|"DepthLimitExceeded") => "XDR decoding or validation error.",
                ("char","REPLACEMENT_CHARACTER") => "The Unicode replacement character U+FFFD, often used for invalid input.",
                ("ScVal"|"ScValType"|"ScError"|"ScErrorCode"|"ScErrorType", "VARIANTS"|"VARIANTS_STR") => "The declared variants of this XDR type, as discriminants or names.",
                ("ScVal"|"ScValType"|"ScError"|"ScErrorCode"|"ScErrorType","I128"|"U32"|"Storage"|"Contract"|"Value"|"UnexpectedSize"|"UnexpectedType"|"MissingValue"|"Void"|"LedgerKeyNonce"|"Map"|"Vec") => "Stellar XDR discriminant or variant. The enclosing type determines the encoded tag.",
                ("Ordering","Equal"|"Less"|"Greater") => "Comparison result indicating the ordering of two values.",
                ("Bound","Excluded"|"Included") => "A range endpoint that excludes or includes the specified value.",
                ("Entry","Occupied"|"Vacant") => "The map entry for a key that is already present or is available for insertion.",
                ("IntErrorKind",_) => "Reason an integer could not be parsed.",
                ("xdr","r#const") => "Constants from the generated Stellar XDR schema.",
                ("array","from_fn") => "Build an array by calling the closure once per index, in ascending order.",
                ("mem","swap") => "Exchange two values without dropping either one.",
                ("mem","replace") => "Store a new value and return the previous value.",
                ("mem","take") => "Return the previous value and leave its default in place.",
                _ => "",
            };
            if !note.is_empty() {
                return Some(markdown(&format!("{owner}::{name}"), note));
            }
        }
        if i > 0 && matches!(s.word(i - 1), "." | ":") {
            if let Some(note) = method_note(name) {
                return Some(markdown(name, note));
            }
        }
        if let Some(ty) = name.strip_prefix("NonZero") {
            let normalized = ty.to_lowercase();
            if sdk::primitive(&normalized)
                || matches!(normalized.as_str(), "i8" | "u8" | "i16" | "u16")
            {
                return Some(markdown(
                    &format!("type {name} = NonZero<{normalized}>"),
                    "An integer that cannot contain zero.",
                ));
            }
        }
        None
    }
}

fn method_note(name: &str) -> Option<&'static str> {
    Some(match name {
        "valid" => "Return the valid UTF-8 text in the current chunk.",
        "invalid" => "Return the bytes that could not be decoded as UTF-8 after this chunk.",
        "utf8_error" => "Inspect the decoding error without consuming the original bytes.",
        "remainder" | "into_remainder" => "Return the elements outside the complete chunks.",
        "short" => "Construct a short Soroban symbol from a string of up to nine supported characters.",
        "logger" => "Get the environment’s diagnostic logging service.",
        "from_contract_error" => "Create a contract error with the supplied numeric code.",
        "from_scerror" => "Convert the XDR representation of an error into a Soroban error.",
        "from_type_and_code" => "Create a Soroban error with an explicit category and code.",
        "get_code" => "Read the numeric error code.",
        "is_type" => "Check the category of this Soroban error.",
        "is_code" => "Check this Soroban error against a specific error code.",
        "topics" => "Encode the indexed topics of this contract event.",
        "data" => "Encode the non-indexed payload of this contract event.",
        "variants" => "Iterate over variants of this Stellar XDR type.",
        "discriminant" => "Read the tag that selects this variant.",
        "validate" => "Check the encoded value against the type’s structural constraints.",
        "pkg" => "Version of the XDR package used for the schema.",
        "get_metadata" => "Read the token metadata stored in the contract instance.",
        "set_metadata" => "Store this token’s metadata in the contract instance.",
        "from" | "into" => "Infallible conversion between the source and destination types via From or Into.",
        "try_from" | "try_into" => "Convert to the destination type, returning a Result with a conversion error on failure.",
        "from_val" | "into_val" => "Convert a value through the Soroban environment. A failed infallible conversion traps.",
        "try_from_val" | "try_into_val" => "Convert through the Soroban environment and return a Result containing the value or the conversion error.",
        "from_xdr" => "Decode XDR bytes into the requested type and return a Result.",
        "to_xdr" => "Encode a Soroban value as XDR bytes.",
        "unwrap_optimized" => "Extract a present value or successful result. Failure traps.",
        "expect_optimized" => "Extract the expected successful value. Failure traps.",
        "unwrap_infallible" => "Extract a successful value when the error type is uninhabited.",
        "unwrapped" => "Iterate over successful items, trapping on a conversion failure.",
        "unpaired_surrogate" => "Return the unpaired UTF-16 code unit that produced the decoding error.",
        "into_iter" => "Convert a collection or borrowed view into an iterator over its elements.",
        "extend" => "Append the elements produced by the supplied iterator.",
        "clone" => "Produce a separate value using the Clone implementation.",
        "cmp" | "partial_cmp" => "Compare two values and report their relative ordering.",
        "clamp" => "Restrict a value to the supplied inclusive bounds.",
        "default" => "Construct the type's default value.",
        "borrow" => "Borrow a reference to the value through the Borrow trait.",
        "cast_const" => "Convert a mutable pointer to a read-only pointer without moving the pointed-to value.",
        "is_null" => "Check whether this pointer is null.",
        "get_ref" => "Return a shared reference to the underlying value.",
        "abi_decode" => "Decode Solidity ABI bytes into the specified value.",
        "abi_encode" => "Encode this value using the Solidity ABI.",
        "spec_xdr" => "Return the encoded contract specification for this type.",
        name if name.starts_with("spec_xdr_") => "Return the encoded contract specification for this entry point.",
        _ => return None,
    })
}
