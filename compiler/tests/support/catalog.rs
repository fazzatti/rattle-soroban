use std::collections::BTreeMap;

macro_rules! expected_abi {
    ($( $(#[$mod_attr:meta])* mod $module:ident $namespace:literal {
        $( $(#[$attr:meta])* { $export:literal, $($min:literal)?, $($max:literal)?,
            fn $name:ident($($arg:ident: $ty:ident),*) -> $ret:ident } )*
    })*) => {
        pub const API:&[(&str,&str,&str,&[&str],&str)]=&[$($( ($namespace,$export,stringify!($name),&[$(stringify!($ty)),*],stringify!($ret)), )*)*];
    };
}
soroban_env_common::call_macro_with_all_host_functions!(expected_abi);

fn source_type(s: &str) -> &str {
    match s {
        "Void" => "()",
        "Val" | "ExecutableTagObject" => "Val",
        "U32Val" | "StorageType" | "ContractTtlExtension" => "u32",
        "U64Object" | "U64Val" => "u64",
        "I64Object" => "i64",
        "U128Object" => "u128",
        "I128Object" => "i128",
        "VecObject" => "Vec<Val>",
        "MapObject" => "Map<Val,Val>",
        "Bool" => "bool",
        _ => s.trim_end_matches("Object").trim_end_matches("Val"),
    }
}

type Imports = BTreeMap<(&'static str, &'static str), usize>;

pub fn catalog() -> (String, Imports) {
    let mut source = "#![dialect(Rust)]\n#![soroban]\n".to_owned();
    let mut expected = BTreeMap::new();
    for (i, &(ns, export, id, args, result)) in API.iter().enumerate().filter(|(_, f)| f.0 != "t") {
        expected.insert((ns, export), args.len());
        let params = args
            .iter()
            .enumerate()
            .map(|(i, t)| format!("a{i}: {}", source_type(t)))
            .collect::<Vec<_>>()
            .join(", ");
        let args = (0..args.len())
            .map(|i| format!("a{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        source += &format!(
            "#[contract] pub fn h{i}({params}) -> {} {{ host::{id}({args}) }}\n",
            source_type(result)
        );
    }
    (source, expected)
}
