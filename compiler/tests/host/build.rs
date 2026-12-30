//! Derive test modules from the Rattle inputs. The native SDK clients and the
//! Wasm under test must see the same types, methods and executable statements.
mod annotations;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn module(out: &Path, name: &str, source: &Path) {
    println!("cargo:rerun-if-changed={}", source.display());
    let code = annotations::strip(fs::read_to_string(source).unwrap());
    let path = out.join(name).with_extension("rs");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, code).unwrap();
}

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["sdk_storage", "sdk_releases"] {
        module(
            &out,
            name,
            &Path::new("../fixtures").join(name).with_extension("rt"),
        );
    }
    // The SDK resolves file literals from the Cargo manifest. Rattle
    // resolves this one from the directory containing the input.
    println!("cargo:rerun-if-changed=../parity/files/rates.wasm");
    let desk = annotations::strip(include_str!("../parity/files/desk.rt").to_owned());
    fs::write(
        out.join("desk.rs"),
        desk.replace("\"rates.wasm\"", "\"../parity/files/rates.wasm\""),
    )
    .unwrap();
    for row in include_str!("public.tsv").lines() {
        let (name, file) = row.split_once('\t').unwrap();
        module(&out, name, &Path::new("../../..").join(file));
    }
    module(
        &out,
        "roster",
        Path::new("../../../examples/roster/roster.rt"),
    );
    for name in [
        "fallible/archive_service",
        "fallible/borrowed_gateway",
        "fallible/headers",
        "fallible/page_service",
        "fallible/byte_gateway",
        "fallible/invoke",
        "fallible/optional_gateway",
        "fallible/page_gateway",
        "values/borrowed_store/guest",
        "values/byte_store/guest",
        "values/heap_slice/guest",
        "values/inferred/guest",
        "values/inferred_get/guest",
        "values/optional_inputs/guest",
        "values/tuple_args/guest",
        "values/wire/byte_words",
        "values/wire/constructor_thirteen",
        "values/wire/deployment_inputs",
        "values/wire/guest",
        "values/wire/inputs",
        "values/wire/recovery",
        "values/wire/returns",
        "values/wire/sparse",
    ] {
        module(
            &out,
            name,
            &Path::new("tests").join(name).with_extension("rt"),
        );
    }
}
