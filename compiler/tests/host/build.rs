//! The native harness embeds the same standalone Rust SDK crates used in
//! the Wasm comparisons. Only two small compiler fixtures need annotation removal.
mod annotations;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for fixture in ["sdk_storage", "sdk_releases"] {
        let path = format!("../fixtures/{fixture}.rt");
        println!("cargo:rerun-if-changed={path}");
        let code = annotations::strip(fs::read_to_string(path).unwrap());
        fs::write(out.join(format!("{fixture}.rs")), code).unwrap();
    }
    for row in include_str!("public.tsv").lines() {
        let (name, _) = row.split_once('\t').unwrap();
        let path = Path::new("guest").join(name).join("src/lib.rs");
        println!("cargo:rerun-if-changed={}", path.display());
        let code = fs::read_to_string(path).unwrap();
        // no_std belongs to the SDK crate root, not a nested test module.
        let module = code.strip_prefix("#![no_std]").unwrap();
        fs::write(out.join(format!("{name}.rs")), module).unwrap();
    }
}
