//! Check the Rattle integer kernels with and without their proof clauses.
use rattle_soroban::{compile, compile_unverified, verifier::verify};
use std::{collections::BTreeSet, fmt::Write};

const TYPES: [&str; 12] = [
    "i8", "u8", "i16", "u16", "isize", "usize", "i32", "u32", "i64", "u64", "i128", "u128",
];

// Soroban has no sub-word or pointer-sized ABI arguments. Each guest
// receives a full scalar, narrows locally and widens only the final result.
fn wire(t: &str) -> &str {
    match t {
        "i8" | "i16" | "isize" => "i32",
        "u8" | "u16" | "usize" => "u32",
        _ => t,
    }
}

fn widen(expr: String, ret: &str, t: &str, opposite: &str) -> String {
    if wire(t) == t {
        return expr;
    }
    let full = wire(t);
    let other = wire(opposite);
    match ret {
        "T" => format!("({expr}) as {full}"),
        "O" => format!("({expr}) as {other}"),
        "U" => format!("({expr}) as u32"),
        "Option<T>" => format!("({expr}).map(|x| x as {full})"),
        "Option<O>" => format!("({expr}).map(|x| x as {other})"),
        "(T,T)" => format!("let (x,y) = {expr}; (x as {full},y as {full})"),
        "(T,bool)" => format!("let (x,y) = {expr}; (x as {full},y)"),
        _ => expr,
    }
}

fn source(t: &str, rules: bool) -> (String, String) {
    let signed = t.starts_with('i');
    let class = if signed { "signed" } else { "unsigned" };
    let width = &t[1..];
    let u = format!("u{width}");
    let opposite = format!("{}{width}", if signed { "u" } else { "i" });
    let len = width.parse::<usize>().unwrap_or(32) / 8;
    let mut methods = BTreeSet::new();
    let mut table = String::new();
    let mut program = String::from(
        "#![dialect(Rust)]\n#![soroban]\nuse soroban_sdk::{contract,contractimpl,BytesN,Env};\n\
        #[contract]\npub struct Integers;\n#[contractimpl]\nimpl Integers {\n",
    );
    for line in include_str!("integer_methods/methods.tsv").lines() {
        let [scope, name, args, ret, expression]: [&str; 5] =
            line.split('\t').collect::<Vec<_>>().try_into().unwrap();
        if scope != "all" && scope != class && scope != t {
            continue;
        }
        assert!(methods.insert(name));
        let mut setup = String::new();
        let params = args
            .chars()
            .filter(|c| *c != '-')
            .map(|c| {
                let ty = match c {
                    'n' => "u32",
                    'o' => &opposite,
                    'e' => "Env",
                    'f' => "bool",
                    'a'..='d' => t,
                    _ => panic!("unknown parameter {c}"),
                };
                if wire(ty) != ty {
                    write!(setup, "let {c} = {c} as {ty}; ").unwrap();
                }
                format!("{c}: {}", wire(ty))
            })
            .collect::<Vec<_>>()
            .join(", ");
        let output = ret
            .replace("Option", "option")
            .replace('T', wire(t))
            .replace('O', wire(&opposite))
            .replace('U', wire(&u))
            .replace("option", "Option")
            .replace("<N>", &format!("<{len}>"));
        let expr = expression.replace("T::", &format!("{t}::"));
        assert!(expr.contains(&format!("{name}(")));
        let expr = widen(expr, ret, t, &opposite);
        let clause = if rules { "reads {} " } else { "" };
        writeln!(
            program,
            "    pub fn {name}({params}) -> {output} {clause}{{ {setup}{expr} }}"
        )
        .unwrap();
        writeln!(table, "{t}\t{name}\t{args}").unwrap();
    }
    assert_eq!(
        methods.len(),
        if t == "u8" { 126 } else { 109 },
        "{t} needs a new toolchain review"
    );
    program.push_str("}\n");
    (program, table)
}

#[test]
fn every_integer_kernel_is_pure_and_verification_preserves_its_wasm() {
    let mut cases = String::new();
    for ty in TYPES {
        let (checked, table) = source(ty, true);
        let (reference, _) = source(ty, false);
        let module = compile(&checked, true).unwrap_or_else(|e| panic!("{ty}: {e}"));
        let raw = compile_unverified(&reference).unwrap();
        assert_eq!(module.wasm, raw.wasm);
        verify(&module.wasm, &module.checks.unwrap().contracts, None).unwrap();
        cases.push_str(&table);
    }
    assert_eq!(cases.lines().count(), 1325);
}
