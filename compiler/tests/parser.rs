//! Exercise parsing and manifest validation through the public compiler.
use rattle_soroban::compile;

const EXAMPLE: &str = r#"#![dialect(Rust)]
#[contract] pub fn read() -> u32 { 0 }
#[contract] pub fn write() -> u32 {
    let next = 0 + 1;
    storage::set("x", next);
    next
}"#;

const CHECKED: &str = r#"#![dialect(Rust)]
#[contract]
pub fn update(amount: u32) -> u32
    requires { x + amount <= u32::MAX }
    traps_if { x + amount > u32::MAX }
    ensures { result ≡ old(x) + amount }
    ensures { x ≡ result }
    modifies { x }
{
    let next = storage::get_or_default("x", 0) + amount;
    storage::set("x", next);
    next
}"#;

#[test]
fn accepts_multiple_contract_functions() {
    assert!(compile(EXAMPLE, false).is_ok());
}

#[test]
fn rejects_unknown_specification_clauses() {
    let input = EXAMPLE.replace("-> u32 {", "-> u32 assumes { result > 0 } {");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_unknown_attributes() {
    let input = EXAMPLE.replace("pub fn read", "#[never_panics] pub fn read");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_duplicate_exports() {
    let input = EXAMPLE.replace("pub fn read", "pub fn write");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_address_arguments() {
    let input = EXAMPLE.replace("read()", "read(user: Address)");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_unknown_locals() {
    let input = EXAMPLE.replace("0 + 1", "unknown + 1");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_out_of_range_constants() {
    let input = EXAMPLE.replace("0 + 1", "0 + 4294967296");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_u64_constants() {
    let input = EXAMPLE.replace("0 + 1", "0 + 1u64");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_oversized_storage_symbols() {
    let input = EXAMPLE.replace("\"x\"", "\"longsymbol\"");
    assert!(compile(&input, false).is_err());
}

#[test]
fn rejects_extra_storage_arguments() {
    let input = EXAMPLE.replace("next);", "next, 0);");
    assert!(compile(&input, false).is_err());
}

#[test]
fn accepts_new_exports_and_composed_expressions() {
    let src = r#"#![dialect(Rust)]
        #[contract]
        pub fn score() -> u32 {
            let base = storage::get_or_default("round1", 11);
            storage::set("round2", base + (2 + 3));
            base + 5
        }"#;
    let object = compile(src, false).unwrap().object;
    let exports = wasmparser::Parser::new(0)
        .parse_all(&object)
        .find_map(|section| {
            if let wasmparser::Payload::ExportSection(exports) = section.unwrap() {
                Some(exports)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(exports.into_iter().next().unwrap().unwrap().name, "score");
}

#[test]
fn accepts_inline_operators_and_preserves_source_lines() {
    let src = CHECKED
        .replace("<=", "≤")
        .replace(" > ", " ≥ ")
        .replace("x ≡ result", "x ≠ (result + 1)");
    let checks = compile(&src, false).unwrap().checks.unwrap();
    let spec = serde_json::to_value(checks).unwrap();
    let clauses = &spec[0]["clauses"];
    assert_eq!(clauses[0]["op"], "<=");
    assert_eq!(clauses[1]["op"], ">=");
    assert_eq!(clauses[2]["op"], "==");
    assert_eq!(clauses[2]["line"], 6);
    assert_eq!(clauses[3]["op"], "!=");
}

#[test]
fn leaves_math_operators_in_raw_strings_unchanged() {
    let src = r##"#![dialect(Rust)] #[contract] pub fn glyphs() -> &str { r#"≡ ≠ ≥ ≤"# }"##;
    let escaped = r#"#![dialect(Rust)] #[contract] pub fn glyphs() -> &str {
        "\u{2261} \u{2260} \u{2265} \u{2264}"
    }"#;
    assert_eq!(
        compile(src, false).unwrap().object,
        compile(escaped, false).unwrap().object
    );
}

#[test]
fn accepts_an_inline_specification() {
    assert!(compile(CHECKED, true).unwrap().checks.is_some());
}

#[test]
fn rejects_duplicate_arguments() {
    let input = CHECKED.replace("amount: u32", "amount: u32, amount: u32");
    assert!(compile(&input, true).is_err());
}

#[test]
fn reserves_old_for_initial_storage() {
    let input = CHECKED.replace("amount: u32", "old: u32");
    assert!(compile(&input, true).is_err());
}

#[test]
fn reserves_result_for_the_return_value() {
    let input = CHECKED.replace("amount: u32", "result: u32");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_signed_arguments() {
    let input = CHECKED.replace("amount: u32", "amount: i64");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_ambiguous_argument_and_storage_names() {
    let input = CHECKED.replace("amount: u32", "amount: u32, x: u32");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_oversized_argument_names() {
    let input = CHECKED.replace("amount: u32", "arg_name_longer_than_thirty_characters: u32");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_more_than_32_arguments() {
    let args = (0..32).map(|i| format!("arg{i}: u32,")).collect::<String>();
    let input = CHECKED.replace("amount: u32", &format!("{args}amount: u32"));
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_expressions_inside_old() {
    let input = CHECKED.replace("old(x)", "old(x + 1)");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_old_of_an_argument() {
    let input = CHECKED.replace("old(x)", "old(amount)");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_old_of_an_unknown_storage_key() {
    let input = CHECKED.replace("old(x)", "old(typo)");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_locals_in_postconditions() {
    let input = CHECKED.replace("x ≡ result", "next == result");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_assignment_in_a_specification() {
    let input = CHECKED.replace("x ≡ result", "x = result");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_boolean_disjunction_in_a_specification() {
    let input = CHECKED.replace("x ≡ result", "x == result || true");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_multiplication_in_a_specification() {
    let input = CHECKED.replace("x ≡ result", "x == result * 2");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_old_in_a_precondition() {
    let input = CHECKED.replace("requires { x", "requires { old(x)");
    assert!(compile(&input, true).is_err());
}

#[test]
fn rejects_result_in_a_precondition() {
    let input = CHECKED.replace("requires { x", "requires { result");
    assert!(compile(&input, true).is_err());
}
