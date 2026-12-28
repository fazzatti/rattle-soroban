//! Resolve the names in a complete SDK 30 specification before rendering
//! Rust. A path may be declared in a later contractspecv0 section.
use super::*;
use stellar_xdr::SC_SPEC_TYPE_NAME_LIMIT;

type Name = StringM<SC_SPEC_TYPE_NAME_LIMIT>;

// soroban-spec 30.1 names::{RESERVED_NAMES, GENERATED_NAMES}. Some older
// contracts export events with these names, even when new types cannot.
const TAKEN: &str = "
    Val bool u32 i32 u64 i64 u128 i128 U256 I256 Timepoint Duration
    Bytes BytesN Hash String Symbol Address MuxedAddress Vec Map Option Result
    Fp Fp2 Fr G1Affine G2Affine Bls12381Fp Bls12381Fp2 Bls12381Fr Bls12381G1Affine
    Bls12381G2Affine Bn254Fp Bn254Fr Bn254G1Affine Bn254G2Affine BnScalar
    Contract Client Args WASM";

fn references<'a>(ty: &'a mut D, uses: &mut Vec<&'a mut Name>) {
    match ty {
        D::Udt(t) => uses.push(&mut t.name),
        D::Option(t) => references(&mut t.value_type, uses),
        D::Vec(t) => references(&mut t.element_type, uses),
        D::Map(t) => {
            references(&mut t.key_type, uses);
            references(&mut t.value_type, uses);
        }
        D::Result(t) => {
            references(&mut t.ok_type, uses);
            references(&mut t.error_type, uses);
        }
        D::Tuple(t) => {
            for part in t.value_types.iter_mut() {
                references(part, uses);
            }
        }
        _ => {}
    }
}

fn key(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"::").unwrap_or(bytes)
}

fn base(bytes: &[u8]) -> &[u8] {
    match bytes.windows(2).rposition(|pair| pair == b"::") {
        Some(i) => &bytes[i + 2..],
        None => bytes,
    }
}

// The XDR limit applies to bytes. Avoid splitting a code point in a valid
// UTF-8 name. Rendering validates the final identifier separately.
fn numbered(stem: &[u8], number: usize) -> Vec<u8> {
    let suffix = number.to_string();
    let room = SC_SPEC_TYPE_NAME_LIMIT as usize - suffix.len();
    let mut part = &stem[..stem.len().min(room)];
    if let Ok(text) = std::str::from_utf8(stem) {
        while !text.is_char_boundary(part.len()) {
            part = &part[..part.len() - 1];
        }
    }
    [part, suffix.as_bytes()].concat()
}

pub(super) fn names(spec: &mut [Entry], sdk_import: bool, notes: &mut String) -> Res<()> {
    let mut defs = vec![];
    let mut uses = vec![];
    for entry in spec {
        defs.push(match entry {
            Entry::FunctionV0(f) => {
                for arg in f.inputs.iter_mut() {
                    references(&mut arg.type_, &mut uses);
                }
                for ty in f.outputs.iter_mut() {
                    references(ty, &mut uses);
                }
                continue;
            }
            Entry::UdtStructV0(s) => {
                for field in s.fields.iter_mut() {
                    references(&mut field.type_, &mut uses);
                }
                &mut s.name
            }
            Entry::UdtUnionV0(u) => {
                for case in u.cases.iter_mut() {
                    if let Case::TupleV0(c) = case {
                        for ty in c.type_.iter_mut() {
                            references(ty, &mut uses);
                        }
                    }
                }
                &mut u.name
            }
            Entry::UdtEnumV0(e) => &mut e.name,
            Entry::UdtErrorEnumV0(e) => &mut e.name,
            Entry::EventV0(e) => {
                for field in e.params.iter_mut() {
                    references(&mut field.type_, &mut uses);
                }
                &mut e.name
            }
        });
    }
    let qualified = |bytes: &[u8]| base(bytes) != bytes;
    // Standalone client and interface generation have an existing policy
    // for simple names. contractimport! always reserves SDK names.
    if !sdk_import && !defs.iter().chain(&uses).any(|n| qualified(n)) {
        return Ok(());
    }
    for name in defs.iter().chain(&uses) {
        if base(name).is_empty() {
            return Err(format!(
                "empty last segment in SDK type name {:?}",
                String::from_utf8_lossy(name)
            ));
        }
    }
    let mut paths = BTreeMap::new();
    for name in &defs {
        if let Some(previous) = paths.insert(key(name).to_vec(), name.to_vec()) {
            if qualified(&previous) || qualified(name) {
                return Err(format!(
                    "duplicate qualified SDK type {:?}",
                    String::from_utf8_lossy(name)
                ));
            }
        }
    }
    for name in &uses {
        if qualified(name) && !paths.contains_key(key(name)) {
            return Err(format!(
                "undefined qualified SDK type {:?}",
                String::from_utf8_lossy(name)
            ));
        }
    }

    // Claim simple names, then qualified paths in byte order. All natural
    // winners (including e.g. Trade2) precede any generated suffixes.
    let mut taken: BTreeSet<_> = TAKEN
        .split_whitespace()
        .map(|s| s.as_bytes().to_vec())
        .collect();
    let mut resolved = BTreeMap::new();
    for pass in [false, true] {
        for (id, path) in &paths {
            if qualified(path) == pass && taken.insert(base(path).to_vec()) {
                resolved.insert(id.clone(), base(path).to_vec());
            }
        }
    }
    let mut next = BTreeMap::new();
    for (id, path) in paths {
        let stem = base(&path);
        let name = resolved.entry(id).or_insert_with(|| {
            let index = next.entry(stem.to_vec()).or_insert(1);
            loop {
                *index += 1;
                let candidate = numbered(stem, *index);
                if taken.insert(candidate.clone()) {
                    break candidate;
                }
            }
        });
        if *name != path {
            let why = if name.as_slice() == stem {
                "path"
            } else {
                "collision"
            };
            writeln!(
                notes,
                "// SDK {why} {:?} -> {:?}",
                String::from_utf8_lossy(&path),
                String::from_utf8_lossy(name)
            )
            .unwrap();
        }
    }
    for slot in defs.into_iter().chain(uses) {
        if let Some(name) = resolved.get(key(slot)) {
            *slot = name.clone().try_into().unwrap();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_preserve_utf8_when_trimming_a_full_length_name() {
        let limit = SC_SPEC_TYPE_NAME_LIMIT as usize;
        let stem = "é".repeat(limit / 2);
        let output = numbered(stem.as_bytes(), 9);
        assert_eq!(output.len(), limit - 1);
        assert_eq!(
            std::str::from_utf8(&output).unwrap(),
            format!("{}9", &stem[..limit - 2])
        );
        let binary = numbered(&vec![0xff; limit], 10);
        assert_eq!(binary.len(), limit);
        assert!(binary.ends_with(b"10"));
    }
}
