//! Signatures that depend on the contract or the syntax at the call site.
//! Completion, hover, argument hints and subsequent member lookups use the
//! same input and output types, including on incomplete source.
use crate::{
    infer::{generics, Receiver},
    sdk,
    symbols::{header_start, Decl, Kind},
    Document,
};
use rattle_soroban::StorageInfo;

#[derive(Clone)]
pub struct Call {
    pub name: String,
    pub params: Vec<String>,
    pub output: String,
    pub docs: String,
}

impl Call {
    fn new(name: &str, params: Vec<String>, output: &str, docs: &str) -> Self {
        Self {
            name: name.into(),
            params,
            output: output.into(),
            docs: docs.into(),
        }
    }

    pub fn label(&self) -> String {
        let mut label = format!("fn {}({})", self.name, self.params.join(", "));
        if self.output != "()" {
            label.push_str(" -> ");
            label.push_str(&self.output);
        }
        label
    }
}

impl Document {
    pub fn client(&self, name: &str) -> Option<&Decl> {
        self.index
            .entries
            .values()
            .find(|d| d.client.as_deref() == Some(name))
    }

    pub fn generated_call(&self, r: &Receiver, name: &str) -> Option<Call> {
        if !r.instance && r.ty == "host" {
            return host_calls().get(name).cloned();
        }
        self.generated(r).into_iter().find(|c| c.name == name)
    }

    pub fn generated(&self, r: &Receiver) -> Vec<Call> {
        let name = sdk::base(&r.ty);
        if r.instance {
            if let Some(slot) = self.slot_at(r.at) {
                return slot.calls(self.in_rule(r.at));
            }
        } else if name == "token" {
            return token_calls();
        }
        if let Some(client) = self.client(name) {
            return self.client_calls(r, client);
        }
        if !r.instance
            && self.index.named(name).any(|d| {
                d.kind == Kind::Struct
                    && (header_start(&self.src, d.span.start)..d.span.start)
                        .any(|j| self.src.word(j) == "Default")
            })
        {
            return vec![Call::new(
                "default",
                vec![],
                name,
                "Construct the declared default for each field.",
            )];
        }
        if let Some(event) = self.index.named(name).find(|d| d.kind == Kind::Event) {
            if r.instance {
                return vec![Call::new(
                    "publish",
                    vec!["env: &Env".into()],
                    "()",
                    "Publish this event using the contract environment. Topic fields are indexed.",
                )];
            }
            let fields: Vec<_> = self
                .index
                .children(event.name)
                .map(|d| d.label.clone())
                .collect();
            return ["emit", "publish"]
                .map(|method| {
                    Call::new(
                        method,
                        fields.clone(),
                        "()",
                        "Publish this event using its fields in declaration order.",
                    )
                })
                .into();
        }
        vec![]
    }

    fn client_calls(&self, r: &Receiver, client: &Decl) -> Vec<Call> {
        let mut calls = vec![];
        if !r.instance {
            calls.push(Call::new(
                "new",
                vec!["env: &Env".into(), "address: &Address".into()],
                &r.ty,
                "Bind the client to the target contract. Construction does not invoke it.",
            ));
        }
        // A second contractclient(impl_only = true) adds methods to the
        // original client without generating another constructor.
        let methods: Vec<_> = self
            .index
            .entries
            .values()
            .filter(|d| d.client == client.client)
            .flat_map(|d| self.index.children(d.name))
            .collect();
        for d in &methods {
            let name = self.src.word(d.name);
            let mut params = vec![];
            if !r.instance {
                params.push("target: Address".into());
            }
            for arg in self
                .index
                .children(d.name)
                .filter(|d| sdk::base(&d.ty) != "Env")
            {
                let prefix = if r.instance { "&" } else { "" };
                params.push(format!(
                    "{}: {prefix}{}",
                    self.src.word(arg.name),
                    sdk::unborrow(&arg.ty)
                ));
            }
            let ty = self.expanded_type(&d.ty);
            let (ok, err) = match generics(&ty).as_slice() {
                [ok, err] if sdk::base(&ty) == "Result" => (*ok, *err),
                _ => (ty.as_str(), "Error"),
            };
            let output = if r.instance { ok } else { &d.ty };
            let mut docs = d.doc(&self.src);
            if !docs.is_empty() {
                docs.push_str("\n\n");
            }
            docs.push_str(if r.instance {
                "Invoke the bound contract. A contract error traps."
            } else {
                "Invoke the target contract with the declared return type."
            });
            calls.push(Call::new(name, params.clone(), output, &docs));
            let attempt = format!("try_{name}");
            if !methods.iter().any(|m| self.src.word(m.name) == attempt) {
                let result = if r.instance {
                    format!("Result<Result<{ok}, ConversionError>, Result<{err}, InvokeError>>")
                } else {
                    format!("Result<{ok}, Error>")
                };
                calls.push(Call::new(
                    &attempt,
                    params,
                    &result,
                    "Invoke the contract and inspect failure as a result.",
                ));
            }
        }
        calls
    }

    // Keep explicit declarations useful in a half-written method. For a
    // checked buffer prefer the compiler's expanded type and key layout.
    pub fn slot_at(&self, i: usize) -> Option<Slot> {
        let s = &self.src;
        if let Some(info) = self.storage_at(i) {
            return Some(Slot::from(info));
        }
        let d = self.index.named(s.word(i)).rev().find(|d| d.visible(i))?;
        if d.kind != Kind::Static {
            return None;
        }
        let domain = (header_start(s, d.span.start)..d.span.start)
            .map(|j| s.word(j))
            .find(|n| crate::infer::is_storage(n))?;
        let ty = self.expanded_type(&d.ty);
        let (keys, value) = if sdk::base(&ty) == "Table" {
            let args = generics(&ty);
            (vec![args.first()?.to_string()], args.get(1)?.to_string())
        } else {
            (vec![], ty)
        };
        Some(Slot {
            domain: domain.to_string(),
            keys,
            value,
        })
    }
}

pub struct Slot {
    pub domain: String,
    pub keys: Vec<String>,
    pub value: String,
}

impl From<&StorageInfo> for Slot {
    fn from(info: &StorageInfo) -> Self {
        Self {
            domain: info.domain.into(),
            keys: info.keys.clone(),
            value: info.value.clone(),
        }
    }
}

impl Slot {
    pub fn label(&self, name: &str) -> String {
        let keys = if self.keys.is_empty() {
            String::new()
        } else {
            format!("[{}]", self.keys.join(", "))
        };
        format!("{} {name}{keys}: {}", self.domain, self.value)
    }

    fn calls(&self, rule: bool) -> Vec<Call> {
        let keys: Vec<_> = self
            .keys
            .iter()
            .enumerate()
            .map(|(i, t)| {
                if self.keys.len() == 1 {
                    format!("key: {t}")
                } else {
                    format!("key{}: {t}", i + 1)
                }
            })
            .collect();
        let mut out = vec![];
        let mut push = |name: &str, extra: &[&str], ret: &str, help: &str| {
            let mut params = keys.clone();
            params.extend(extra.iter().map(|x| x.to_string()));
            out.push(Call::new(name, params, ret, help));
        };
        push(
            "get",
            &[],
            &self.value,
            "Read the stored value. A missing entry traps.",
        );
        push(
            "get_or",
            &[&format!("default: {}", self.value)],
            &self.value,
            "Read the value or use the supplied default when absent.",
        );
        push("has", &[], "bool", "Check whether the entry exists.");
        if rule {
            push(
                "read",
                &[],
                &self.value,
                "Refer to the stored value in a verification clause.",
            );
        } else {
            push(
                "set",
                &[&format!("value: {}", self.value)],
                "()",
                "Store a value. Include this entry in the modifies clause.",
            );
            if self.domain != "executable_refs" {
                push("remove", &[], "()", "Delete the entry if present.");
            }
            if self.domain != "instance" {
                push(
                    "extend_ttl",
                    &["threshold: u32", "extend_to: u32"],
                    "()",
                    "Extend the entry lifetime when it is below the threshold.",
                );
                push(
                    "extend_ttl_v2",
                    &["extend_to: u32", "min_extension: u32", "max_extension: u32"],
                    "()",
                    "Extend the entry lifetime within the specified ledger bounds.",
                );
            }
        }
        out
    }
}

fn token_calls() -> Vec<Call> {
    // The static Rattle shorthand passes the target first and wraps a
    // fallible result once. Keep parameter names paired with the SDK.
    let mut calls = vec![];
    for m in sdk::methods("StellarAssetClient", true, false, false)
        .filter(|m| !m.name.starts_with("try_"))
    {
        let mut params = vec!["token: Address".into()];
        params.extend(m.params.iter().map(|p| {
            p.replace(": &", ": ")
                .replace("impl Into<MuxedAddress>", "MuxedAddress")
        }));
        calls.push(Call::new(
            m.name,
            params.clone(),
            m.result,
            "Invoke the token contract at the supplied address.",
        ));
        calls.push(Call::new(
            &format!("try_{}", m.name),
            params,
            &format!("Result<{}, Error>", m.result),
            "Call the token contract and return a result on failure.",
        ));
    }
    calls
}

/// These are the low-level imports of the compiler's pinned host. The six
/// entries without upstream documentation get a short local description.
pub fn host_calls() -> &'static std::collections::BTreeMap<&'static str, Call> {
    static CATALOG: std::sync::OnceLock<std::collections::BTreeMap<&str, Call>> =
        std::sync::OnceLock::new();
    CATALOG.get_or_init(|| {
        rattle_soroban::host_functions()
            .map(|f| {
                let description = match f.name {
                    "put_contract_data" => "Write a value under the given key and storage type.",
                    "get_contract_data" => "Read the stored value. An absent key traps.",
                    "has_contract_data" => "Check for a key in the given storage type.",
                    "del_contract_data" => "Remove the entry with this key and storage type.",
                    "compute_hash_sha256" => {
                        "Ask the host for the SHA-256 digest of the supplied bytes."
                    }
                    "verify_sig_ed25519" => "Verify an Ed25519 signature with the host.",
                    _ => f.documentation,
                };
                let params = f
                    .parameters
                    .iter()
                    .map(|(name, ty)| format!("{name}: {ty}"))
                    .collect();
                let output = match f.name {
                    "get_ledger_network_id"
                    | "compute_hash_sha256"
                    | "compute_hash_keccak256"
                    | "upload_wasm" => "BytesN<32>",
                    "get_delegated_signers_for_current_auth_check" => "Vec<Address>",
                    _ => &f.output,
                };
                (f.name, Call::new(f.name, params, output, description))
            })
            .collect()
    })
}
