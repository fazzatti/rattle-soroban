//! Derive the ABI from Stellar's own pinned environment. The X-macro is
//! expanded at compiler build time. Test-only host imports are inaccessible.
use super::*;

pub type Import = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
);

macro_rules! documentation {
    (doc = $text:literal) => {
        $text
    };
    ($($other:tt)*) => {
        ""
    };
}

macro_rules! catalog {
    ($( $(#[$mod_attr:meta])* mod $module:ident $namespace:literal {
        $( $(#[$($attr:tt)*])* { $export:literal, $($min:literal)?, $($max:literal)?,
            fn $name:ident($($arg:ident: $ty:ident),*) -> $ret:ident } )*
    })*) => {
        pub(super) const IMPORTS:&[Import]=&[$($( (stringify!($name),$namespace,$export,&[$(stringify!($ty)),*],stringify!($ret)), )*)*];
        pub(super) const HELP:&[(&[&str], &str)]=&[$($( (&[$(stringify!($arg)),*], concat!($(documentation!($($attr)*)),*)), )*)*];
    };
}
soroban_env_common::call_macro_with_all_host_functions!(catalog);

pub fn get(s: &str) -> Res<&'static Import> {
    IMPORTS
        .iter()
        .find(|i| i.1 != "t" && i.0 == s)
        .ok_or_else(|| format!("unknown Soroban host function {s}"))
}

pub fn ty(raw: &str) -> Ty {
    let simple = raw.trim_end_matches("Object").trim_end_matches("Val");
    match simple {
        "U32" | "StorageType" | "ContractTtlExtension" => Ty::U32,
        "I32" => Ty::I32,
        "U64" => Ty::U64,
        "I64" => Ty::I64,
        "U128" => Ty::U128,
        "I128" => Ty::I128,
        "Bool" => Ty::Bool,
        "Map" => Ty::Map(Box::new(Ty::Val), Box::new(Ty::Val)),
        "Vec" => Ty::Vec(Box::new(Ty::Val)),
        "" | "ExecutableTag" => Ty::Val,
        _ => Ty::simple(simple).unwrap(),
    }
}

pub fn accepts(t: &Ty, raw: &str) -> bool {
    matches!(
        (t, raw),
        (_, "Val")
            | (Ty::Map(..), "MapObject")
            | (Ty::Vec(_) | Ty::Tuple(_), "VecObject")
            | (Ty::BytesN(_), "BytesObject")
    ) || *t == ty(raw)
}

/// Read-only host observations shared by rule validation and the prover.
pub(crate) fn observer(id: &str) -> bool {
    matches!(
        id,
        "bytes_len"
            | "bytes_new"
            | "vec_new"
            | "map_new"
            | "vec_first_index_of"
            | "vec_last_index_of"
            | "vec_len"
            | "map_len"
            | "string_len"
            | "symbol_len"
            | "vec_get"
            | "map_get"
            | "map_key_by_pos"
            | "map_val_by_pos"
            | "map_has"
            | "bytes_get"
            | "vec_front"
            | "vec_back"
            | "bytes_front"
            | "bytes_back"
            | "get_address_from_muxed_address"
            | "get_id_from_muxed_address"
            | "get_delegated_signers_for_current_auth_check"
            | "create_executable_tag"
            | "compute_hash_sha256"
            | "compute_hash_keccak256"
            | "serialize_to_bytes"
            | "address_to_strkey"
            | "string_to_bytes"
            | "bytes_to_string"
            | "i256_val_to_be_bytes"
            | "u256_val_to_be_bytes"
    )
}
