//! SDK compilation is an explicit, trusted Cargo operation. Exercise the
//! CLI boundary with a local stand-in. The parity suite runs the real CLI.
#[path = "support/directory.rs"]
mod case;
use case::{Case, CLI};
use rattle_soroban::{compile_unverified, verifier::digest};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

fn guest(arg: &str) -> Vec<u8> {
    let source = format!(
        "#![dialect(Rust)]\n#![soroban]\n#[contract]pub fn run({arg}:u32)->u32{{ {arg}+1 }}"
    );
    compile_unverified(&source).unwrap().wasm
}

fn project() -> Case {
    let c = Case::new();
    fs::create_dir(c.0.join("my workspace")).unwrap();
    fs::write(c.0.join("my workspace/Cargo.toml"), "[workspace]\n").unwrap();
    fs::write(c.0.join("guest.wasm"), guest("n")).unwrap();
    fs::write(c.0.join("other.wasm"), guest("x")).unwrap();
    let path = c.0.join("stellar");
    fs::write(
        &path,
        r#"#!/bin/sh
set -eu
pwd >"$ROOT/trace"
printf '%s\n' "$@" >>"$ROOT/trace"
while [ "$1" != "--out-dir" ]; do shift; done
out=$2
case "$MODE" in
    fail) echo "guest error" >&2; exit 8 ;;
    empty) exit 0 ;;
    symlink) /bin/ln -s "$ROOT/guest.wasm" "$out/link.wasm"; exit 0 ;;
    broken) echo bad >"$out/guest.wasm"; exit 0 ;;
    multiple) /bin/cp "$ROOT/guest.wasm" "$out/extra.wasm" ;;
esac
/bin/cp "$ROOT/guest.wasm" "$out/chosen_name.wasm"
echo unrelated >"$out/other.txt"
"#,
    )
    .unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    c
}

fn run(c: &Case, args: &[&str], mode: &str, expected: Option<&str>) -> String {
    let result = Command::new(CLI)
        .current_dir(&c.0)
        .args(args)
        .env(
            "PATH",
            if mode == "missing" {
                c.0.join("missing")
            } else {
                c.0.clone()
            },
        )
        .env("ROOT", &c.0)
        .env("MODE", mode)
        .env("TMPDIR", &c.0)
        .output()
        .unwrap();
    let out = String::from_utf8(result.stdout).unwrap();
    let err = String::from_utf8(result.stderr).unwrap();
    assert!(!out.contains("All functions verified."));
    assert!(!out.contains("Rattle / AnTT"));
    assert!(fs::read_dir(&c.0).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("rattle-sdk-")));
    if let Some(want) = expected {
        assert!(!result.status.success(), "{args:?} {out}");
        assert!(err.contains(want), "{args:?} expected {want} in {err}");
    } else {
        assert!(result.status.success(), "{args:?} {err}");
    }
    out
}

const MANIFEST: &str = "my workspace/Cargo.toml";

#[test]
fn a_locked_sdk_build_forwards_feature_and_package_arguments_without_a_shell() {
    let c = project();
    let out = run(
        &c,
        &[
            "build-sdk",
            "--manifest-path",
            MANIFEST,
            "--package",
            "demo-app",
            "--profile",
            "release",
            "--no-default-features",
            "--features",
            "alpha beta",
            "--unverified",
            "--expect-spec",
            "guest.wasm",
            "--verbose",
        ],
        "",
        None,
    );
    assert!(out.contains("Verification skipped"));
    assert!(out.contains("Matching contractspecv0"));
    assert!(out.contains(&digest(&guest("n"))));
    assert!(out.contains("run (1 arguments)"));
    let trace = fs::read_to_string(c.0.join("trace")).unwrap();
    let args = trace.lines().collect::<Vec<_>>();
    assert_eq!(
        args[0],
        c.0.join("my workspace")
            .canonicalize()
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert_eq!(
        &args[1..6],
        &[
            "contract",
            "build",
            "--optimize=true",
            "--locked",
            "--manifest-path"
        ]
    );
    assert_eq!(
        args[6],
        c.0.join(MANIFEST).canonicalize().unwrap().to_str().unwrap()
    );
    assert_eq!(
        &args[7..15],
        &[
            "--package",
            "demo-app",
            "--profile",
            "release",
            "--no-default-features",
            "--features",
            "alpha beta",
            "--out-dir"
        ]
    );
    assert_eq!(
        fs::read(c.0.join("out/unverified/chosen_name.wasm")).unwrap(),
        guest("n")
    );
    assert!(!c.0.join("out/chosen_name.wasm").exists());
    run(
        &c,
        &[
            "build-sdk",
            MANIFEST,
            "--all-features",
            "--unverified",
            "-o",
            "chosen output.wasm",
        ],
        "",
        None,
    );
    assert_eq!(
        fs::read(c.0.join("chosen output.wasm")).unwrap(),
        guest("n")
    );
}

#[test]
fn inspection_and_invalid_arguments_never_run_cargo() {
    let c = project();
    let p = c.0.join("guest.wasm");
    let guest = compile_unverified(include_str!("fixtures/builtins.rt"))
        .unwrap()
        .wasm;
    fs::write(&p, &guest).unwrap();
    let out = run(&c, &["inspect-sdk", "guest.wasm", "--verbose"], "", None);
    assert!(out.contains("Import") && out.contains("structural checks only"));
    std::os::unix::fs::symlink("guest.wasm", c.0.join("Cargo.toml")).unwrap();
    for (args, error) in [
        (
            vec!["build-sdk", "Cargo.toml", "--unverified"],
            "trusted SDK project",
        ),
        (
            vec![
                "build-sdk",
                MANIFEST,
                "--unverified",
                "--features",
                "alpha",
                "--all-features",
            ],
            "Use --all-features alone",
        ),
        (
            vec![
                "build-sdk",
                MANIFEST,
                "--unverified",
                "--all-features",
                "--no-default-features",
            ],
            "Use --all-features alone",
        ),
        (vec!["build-sdk", MANIFEST], "requires --unverified"),
        (vec!["build-sdk", "--unverified"], "Rattle Soroban"),
        (
            vec!["build-sdk", "--unverified", "demo.rt"],
            "trusted SDK project",
        ),
        (
            vec!["build-sdk", MANIFEST, "--unverified", "--unverified"],
            "Duplicate SDK option",
        ),
        (
            vec![
                "build-sdk",
                MANIFEST,
                "--unverified",
                "--features",
                "--verbose",
            ],
            "Missing value",
        ),
        (
            vec!["build-sdk", MANIFEST, "--unverified", "--package"],
            "Missing value",
        ),
        (
            vec!["build-sdk", MANIFEST, "--unverified", "-o", "src/lib.rs"],
            ".wasm output",
        ),
        (
            vec![
                "build-sdk",
                MANIFEST,
                "--unverified",
                "--expect-spec",
                "bad.wasm",
            ],
            "Expected a Wasm file",
        ),
        (vec!["inspect-sdk", MANIFEST], "invalid Soroban Wasm"),
        (
            vec!["inspect-sdk", "guest.wasm", "--unverified"],
            "Unexpected SDK argument",
        ),
        (
            vec!["inspect-sdk", "guest.wasm", "--expect-spec", "other.wasm"],
            "specification differs",
        ),
        (
            vec!["inspect-sdk", "guest.wasm", "other.wasm"],
            "Unexpected SDK argument",
        ),
    ] {
        run(&c, &args, "", Some(error));
    }
    assert!(!c.0.join("trace").exists());
    assert!(!c.0.join("out").exists());
    assert_eq!(fs::read(p).unwrap(), guest);
}

#[test]
fn failed_or_ambiguous_builds_preserve_existing_wasm() {
    let c = project();
    let file = c.0.join("saved.wasm");
    fs::write(&file, b"previous").unwrap();
    for (mode, error) in [
        ("missing", "Cannot run stellar"),
        ("fail", "guest error"),
        ("empty", "found 0"),
        ("multiple", "found 2"),
        ("broken", "invalid Soroban Wasm"),
        ("symlink", "found 0"),
    ] {
        run(
            &c,
            &["build-sdk", MANIFEST, "--unverified", "-o", "saved.wasm"],
            mode,
            Some(error),
        );
        assert_eq!(fs::read(&file).unwrap(), b"previous");
    }
    run(
        &c,
        &[
            "build-sdk",
            MANIFEST,
            "--unverified",
            "-o",
            "saved.wasm",
            "--expect-spec",
            "other.wasm",
        ],
        "",
        Some("specification differs"),
    );
    assert_eq!(fs::read(&file).unwrap(), b"previous");
    run(
        &c,
        &[
            "build-sdk",
            MANIFEST,
            "--unverified",
            "-o",
            "saved.wasm/target.wasm",
        ],
        "",
        Some("Cannot write"),
    );
    assert_eq!(fs::read(file).unwrap(), b"previous");
}
