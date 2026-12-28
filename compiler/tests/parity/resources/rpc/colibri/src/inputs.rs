//! Validate every selected input and both artifact hashes before funding.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
use stellar_xdr::{Limits, ReadXdr, ScVal};

pub struct Program {
    pub file: String,
    pub wasm: Vec<u8>,
}

pub struct Pair {
    pub name: String,
    pub rust: Program,
    pub rattle: Program,
}

pub struct Call {
    pub guest: String,
    pub method: String,
    pub request: String,
    pub args: Vec<ScVal>,
}

pub struct Selection {
    pub calls: Vec<Call>,
    pub excluded: Vec<String>,
    pub selected: String,
}

fn identifier(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn select(guests: &BTreeSet<String>, catalog: &str, candidates: &str) -> Result<Selection> {
    let mut arity = BTreeMap::new();
    let mut lines = catalog.lines();
    ensure!(
        lines
            .next()
            .is_some_and(|s| s.starts_with("guest,method,parameters,")),
        "invalid argument catalog"
    );
    for line in lines {
        let mut parts = line.split(',');
        let g = parts.next().context("missing guest")?;
        let m = parts.next().context("missing method")?;
        let n = parts.next().context("missing arity")?.parse::<usize>()?;
        ensure!(
            guests.contains(g) && identifier(m) && !m.starts_with("__"),
            "unexpected export {g}.{m}"
        );
        ensure!(
            arity.insert(format!("{g}.{m}"), n).is_none(),
            "duplicate export {g}.{m}"
        );
    }
    let mut seen = BTreeSet::new();
    let mut s = Selection {
        calls: vec![],
        selected: String::new(),
        excluded: vec![],
    };
    for line in candidates.lines() {
        let mut parts = line.split('\t');
        let guest = parts.next().context("missing guest")?;
        let method = parts.next().context("missing method")?;
        let request = parts.next().context("missing request")?;
        let key = format!("{guest}.{method}");
        ensure!(
            digest(request) && seen.insert(key.clone()),
            "invalid or duplicate input {key}"
        );
        let Some(expected) = arity.remove(&key) else {
            s.excluded.push(key);
            continue;
        };
        let args = parts
            .map(|hex| {
                Ok(ScVal::from_xdr(
                    hex::decode(hex)?,
                    Limits {
                        depth: 128,
                        len: 1 << 20,
                    },
                )?)
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(args.len() == expected, "wrong arity for {key}");
        s.selected.push_str(line);
        s.selected.push('\n');
        s.calls.push(Call {
            guest: guest.to_owned(),
            method: method.to_owned(),
            request: request.to_owned(),
            args,
        });
    }
    ensure!(
        !s.calls.is_empty() && arity.is_empty(),
        "incomplete invocation selection"
    );
    Ok(s)
}

pub struct Inputs {
    pub compiler: String,
    pub pairs: Vec<Pair>,
    pub selection: Selection,
    pub files: BTreeMap<&'static str, String>,
}

pub fn read(dir: &Path) -> Result<Inputs> {
    let read =
        |name: &str| fs::read_to_string(dir.join(name)).with_context(|| format!("reading {name}"));
    let compiler = read("compiler.sha256")?.trim().to_owned();
    ensure!(digest(&compiler), "invalid compiler digest");
    let hashes = read("sha256.txt")?;
    let mut sums = BTreeMap::new();
    for line in hashes.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        ensure!(
            fields.len() == 2 && digest(fields[0]) && sums.insert(fields[1], fields[0]).is_none(),
            "invalid artifact digest"
        );
    }
    let load = |file: String| -> Result<Program> {
        let wasm = fs::read(dir.join(&file))?;
        let code = hex::encode(Sha256::digest(&wasm));
        ensure!(
            sums.get(file.as_str()) == Some(&code.as_str()),
            "digest mismatch for {file}"
        );
        Ok(Program { file, wasm })
    };
    let source = read("pairs.tsv")?;
    let mut names = BTreeSet::new();
    let mut pairs = vec![];
    let mut normalized = String::new();
    for line in source.lines() {
        let (base, files) = line.split_once('\t').context("malformed pair")?;
        let name = base.strip_prefix("example_").unwrap_or(base);
        ensure!(
            identifier(name) && names.insert(name.to_owned()) && files.split('\t').count() == 2,
            "invalid or duplicate pair {name}"
        );
        let prefix = if base == name { "reference_" } else { "" };
        let rust = load(format!("rust/{prefix}{base}.wasm"))?;
        let rattle = load(format!("rattle/{base}.wasm"))?;
        ensure!(rust.wasm != rattle.wasm, "identical programs for {name}");
        normalized.push_str(&format!("{name}\t{files}\n"));
        pairs.push(Pair {
            name: name.to_owned(),
            rust,
            rattle,
        });
    }
    let catalog = read("arguments.csv")?;
    let raw = read("rpc-inputs.tsv")?;
    let selection = select(&names, &catalog, &raw)?;
    let files = BTreeMap::from([
        ("pairs.tsv", normalized),
        ("source-pairs.tsv", source),
        ("build.json", read("build.json")?),
        ("sha256.txt", hashes),
        ("arguments.csv", catalog),
        ("candidate-inputs.tsv", raw),
    ]);
    Ok(Inputs {
        compiler,
        pairs,
        selection,
        files,
    })
}

#[test]
fn original_exports_are_complete_and_unique() {
    let guests = BTreeSet::from(["counter".to_owned()]);
    let catalog = "guest,method,parameters,other\ncounter,get,0,0\n";
    let row = format!("counter\tget\t{}\n", "a".repeat(64));
    let raw = format!("{row}counter\tlater\t{}\n", "b".repeat(64));
    let s = select(&guests, catalog, &raw).unwrap();
    assert_eq!(s.selected, row);
    assert_eq!(s.excluded, ["counter.later"]);
    assert!(select(&guests, catalog, "").is_err());
    assert!(select(&guests, catalog, &format!("{row}{row}")).is_err());
    assert!(select(&guests, catalog, &row.replace("\n", "\t00000001\n")).is_err());
    assert!(select(&guests, catalog, &row.replace('a', "g")).is_err());
}
