//! Callable signatures from the compiler's SDK parity inventory. See
//! scripts/sdk.mjs. The server never scans a user's Cargo registry.
use std::{collections::BTreeMap, sync::OnceLock};

#[derive(Debug)]
pub struct Method {
    pub name: &'static str,
    pub label: &'static str,
    pub instance: bool,
    pub params: Vec<&'static str>,
    pub note: Option<&'static str>,
    pub result: &'static str,
}

pub const TYPES: &[&str] = &[
    "bool",
    "u32",
    "i32",
    "u64",
    "i64",
    "u128",
    "i128",
    "U256",
    "I256",
    "Timepoint",
    "Duration",
    "Address",
    "MuxedAddress",
    "Symbol",
    "String",
    "Bytes",
    "BytesN",
    "Vec",
    "Map",
    "Option",
    "Result",
    "Error",
    "Val",
    "Env",
    "TokenClient",
    "StellarAssetClient",
    "TokenArgs",
    "StellarAssetArgs",
    "ContractExecutable",
    "ContractExecutableRef",
    "InvokerContractAuthEntry",
    "Hash",
    "InvokeError",
    "Context",
    "ContractContext",
    "CreateContractHostFnContext",
    "CreateContractWithConstructorHostFnContext",
    "SubContractInvocation",
    "Bls12381G1Affine",
    "Bls12381G2Affine",
    "Bls12381Fr",
    "Bls12381Fp",
    "Bls12381Fp2",
    "Bn254G1Affine",
    "Bn254G2Affine",
    "Bn254Fp",
    "Bn254Fr",
];

pub fn unborrow(ty: &str) -> &str {
    let ty = ty.trim_start_matches('&').trim_start();
    ty.strip_prefix("mut ").unwrap_or(ty)
}

pub fn head(ty: &str) -> &str {
    unborrow(ty).split('<').next().unwrap().trim_end()
}

pub fn base(ty: &str) -> &str {
    let head = head(ty);
    match head {
        "token::Client" | "soroban_sdk::token::Client" => "TokenClient",
        _ => head.rsplit("::").next().unwrap_or(head),
    }
}

pub fn primitive(ty: &str) -> bool {
    matches!(ty, "u32" | "i32" | "i64" | "u64" | "i128" | "u128")
}

/// Split a type or signature without splitting a Map<K, V>, tuple or closure.
pub fn arguments(text: &str) -> Vec<&str> {
    let mut result = vec![];
    let mut depth: usize = 0;
    let mut start = 0;
    for (i, ch) in text.char_indices() {
        match ch {
            '<' | '(' | '[' => depth += 1,
            '>' if text[..i].ends_with('-') => {}
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                result.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    if !text[start..].trim().is_empty() {
        result.push(text[start..].trim());
    }
    result
}

impl Method {
    fn parse(label: &'static str, note: Option<&'static str>) -> Self {
        let start = label.find('(').expect("checked SDK signature");
        let (_, function) = label[..start]
            .split_once("fn ")
            .expect("checked function declaration");
        let name = function.split('<').next().unwrap();
        let mut depth: usize = 1;
        let mut end = start + 1;
        for ch in label[start + 1..].chars() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
            end += ch.len_utf8();
        }
        let mut params = arguments(&label[start + 1..end]);
        let instance = params
            .first()
            .is_some_and(|p| matches!(*p, "&self" | "&mut self" | "self" | "mut self"));
        if instance {
            params.remove(0);
        }
        let result = label[end..].strip_prefix(") -> ").unwrap_or("()");
        Self {
            name,
            note,
            label,
            instance,
            params,
            result,
        }
    }

    pub fn output(&self, receiver: &str, explicit: &[String]) -> String {
        if self.name == "concat" && base(receiver) == "Vec" {
            if let Some(inner) = crate::infer::generics(receiver).first() {
                return inner.to_string();
            }
        }
        specialize(self.result, receiver, explicit)
    }
}

pub fn specialize(text: &str, receiver: &str, explicit: &[String]) -> String {
    let args = receiver
        .split_once('<')
        .and_then(|(_, r)| r.strip_suffix('>'))
        .map_or(vec![], arguments);
    let names = match base(receiver) {
        "Map" => ["K", "V"],
        "Instance" | "Persistent" | "Temporary" => ["", ""],
        "BytesN" => ["N", ""],
        _ => ["T", "E"],
    };
    let mut result = String::new();
    for part in text.split_inclusive(|c: char| !c.is_alphanumeric() && c != '_') {
        let word = part.trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_');
        let substitute = match word {
            "Self" => unborrow(receiver),
            "V" if matches!(base(receiver), "Instance" | "Temporary" | "Persistent") => {
                explicit.get(1).map_or(word, String::as_str)
            }
            _ if word == names[0] => args.first().copied().unwrap_or(word),
            _ if word == names[1] => args.get(1).copied().unwrap_or(word),
            _ => word,
        };
        result.push_str(substitute);
        result.push_str(&part[word.len()..]);
        if result.len() > 1024 {
            return String::new();
        }
    }
    result
}

pub fn methods(
    ty: &str,
    instance: bool,
    clone: bool,
    value: bool,
) -> impl Iterator<Item = &'static Method> {
    static CATALOG: OnceLock<BTreeMap<&str, Vec<Method>>> = OnceLock::new();
    let all = CATALOG.get_or_init(|| {
        let mut map = BTreeMap::<_, Vec<_>>::new();
        for (owner, entry) in &crate::sdk_docs::catalog().types {
            for method in entry.methods.values() {
                map.entry(owner.as_str())
                    .or_default()
                    .push(Method::parse(&method.signature, None));
            }
        }
        for &(owner, label, note) in crate::intrinsics::METHODS
            .iter()
            .chain(crate::intrinsics::MODULES)
        {
            map.entry(owner)
                .or_default()
                .push(Method::parse(label, Some(note)));
        }
        map
    });
    let base = base(ty);
    let owner = match base {
        t if primitive(t) => "Integer",
        "TimepointVal" | "DurationVal" | "SymbolVal" | "U256Val" | "I256Val" => "RawVal",
        _ => base,
    };
    let groups = [
        all.get(owner),
        all.get("Clone").filter(|_| clone),
        all.get("Value").filter(|_| value),
    ];
    groups
        .into_iter()
        .flatten()
        .flatten()
        .filter(move |m| m.instance == instance)
}
