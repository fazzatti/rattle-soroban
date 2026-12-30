use crate::{
    navigation::markdown,
    source::Source,
    symbols::{header_start, label, until},
    Document,
};
use std::collections::HashMap;

/// Secondary source references do not assert a resolved type. In particular,
/// imports and macros can introduce names without an in-buffer declaration.
#[derive(Default)]
pub(crate) struct Names {
    pub aliases: HashMap<String, usize>,
    paths: HashMap<String, Vec<(usize, usize)>>,
    generated: HashMap<String, (String, &'static str)>,
    imported_contract: bool,
}

impl Names {
    pub fn new(s: &Source) -> Self {
        let mut names = Self::default();
        for i in 0..s.tokens.len() {
            match s.word(i) {
                "use" => {
                    let end = until(s, i + 1, &[";", "}", "fn", "use"]);
                    for j in i + 1..end {
                        if j >= i + 3 && s.word(j - 1) == "as" {
                            names.aliases.insert(s.word(j).into(), j - 2);
                        }
                        if s.tokens[j].name() {
                            names
                                .paths
                                .entry(s.word(j).into())
                                .or_default()
                                .push((i, end));
                        }
                    }
                }
                "mod" if s.word(i + 2) == "{" => {
                    names
                        .paths
                        .entry(s.word(i + 1).into())
                        .or_default()
                        .push((i, i + 2));
                }
                "struct" | "trait" => {
                    let ty = s.word(i + 1);
                    let attrs = header_start(s, i)..i;
                    if attrs
                        .clone()
                        .any(|j| matches!(s.word(j), "contract" | "contracttrait"))
                    {
                        for (suffix, role) in [
                            ("Args", "argument builder"),
                            ("Client", "contract client"),
                            ("Spec", "specification provider"),
                        ] {
                            names
                                .generated
                                .insert(format!("{ty}{suffix}"), (ty.into(), role));
                        }
                    }
                }
                "name" | "client_name" | "args_name" | "spec_name" if s.word(i + 1) == "=" => {
                    let Some(p) = s.parent(i) else { continue };
                    let attr = crate::language::attribute_owner(s, p);
                    let role = match (attr, s.word(i)) {
                        ("contractclient", _) | ("contracttrait", "client_name") => {
                            "contract client"
                        }
                        ("contractargs", _) | ("contracttrait", "args_name") => "argument builder",
                        ("contractspecfn", _) | ("contracttrait", "spec_name") => {
                            "specification provider"
                        }
                        _ => continue,
                    };
                    let ty = s.word(i + 2).trim_matches('"').rsplit("::").next().unwrap();
                    names
                        .generated
                        .insert(ty.into(), (format!("#[{attr}]"), role));
                }
                "contractimport" if s.word(i + 1) == "!" => names.imported_contract = true,
                "macro_rules" if s.word(i + 1) == "!" => {
                    let name = s.word(i + 2);
                    names
                        .generated
                        .insert(name.into(), (format!("macro_rules! {name}"), "local macro"));
                }
                _ => {}
            }
        }
        names
    }
}

impl Document {
    // Describe the path the author used without guessing a field type or
    // reading the imported Wasm. Only a direct import identifies the record.
    fn imported_field(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let owner = if i > 0 && s.word(i - 1) == "." && s.word(i + 1) != "(" {
            self.receiver(i - 1)?.ty
        } else if s.word(i + 1) == ":" && s.word(i + 2) != ":" {
            let open = s.parent(i).filter(|&open| s.word(open) == "{")?;
            s.word(open.checked_sub(1)?).to_owned()
        } else {
            return None;
        };
        let paths = self.index.sources.paths.get(&owner)?;
        let module = paths.iter().find_map(|&(start, _)| {
            let module = s.word(start + 1);
            (s.word(start) == "use"
                && s.word(start + 2) == ":"
                && s.word(start + 3) == ":"
                && s.word(start + 4) == owner
                && crate::diagnostics::import_site(s, module).is_some())
            .then_some(module)
        })?;
        Some(markdown(
            &format!("{owner}.{}", s.word(i)),
            &format!("The source uses this field on `{module}::{owner}`. Run Verify Current Contract to check it against the imported Wasm."),
        ))
    }

    pub(super) fn source_reference(&self, i: usize) -> Option<String> {
        let s = &self.src;
        let name = s.word(i);
        let names = &self.index.sources;
        if let Some((origin, role)) = names.generated.get(name) {
            return Some(markdown(name, &format!("The {role} declared by {origin}.")));
        }
        if let Some(sources) = names.paths.get(name) {
            let paths = sources
                .iter()
                .take(3)
                .map(|&(a, b)| {
                    let line = s.position(s.start(a)).line + 1;
                    markdown(
                        &label(s, a..b),
                        &format!("The path for {name} appears on line {line}."),
                    )
                })
                .collect::<Vec<_>>();
            return Some(paths.join("\n\n"));
        }
        if names.imported_contract {
            if let Some(description) = self.imported_field(i) {
                return Some(description);
            }
            if name == "WASM" {
                return Some(markdown(
                    "const WASM: &[u8]",
                    "The Wasm bytes of the contract referenced by contractimport!.",
                ));
            }
            if i > 0 && s.word(i + 1) == "(" && matches!(s.word(i - 1), ":" | ".") {
                if let Some(receiver) = self.receiver(i - 1) {
                    if matches!(receiver.ty.as_str(), "Client" | "Args") {
                        return Some(markdown(&format!("{}::{name}",receiver.ty),"Contract interface referenced by contractimport!. The editor does not open the external Wasm."));
                    }
                }
                if i >= 5
                    && s.word(i - 2) == ")"
                    && s.pair(i - 2).is_some_and(|p| {
                        p >= 4 && s.word(p - 4) == "Client" && s.word(p - 1) == "new"
                    })
                {
                    return Some(markdown(
                        name,
                        "Invoke the client interface referenced by contractimport!.",
                    ));
                }
            }
        }
        let mut parent = s.parent(i);
        while let Some(p) = parent {
            if p >= 3 && s.word(p - 3) == "macro_rules" {
                let note = match name {
                    "expr" => "Capture a Rust expression.",
                    "literal" => "Capture a literal value.",
                    "ident" => "Capture an identifier.",
                    _ if s.word(i - 1) == "$" => {
                        "The macro substitutes this captured fragment when expanding the rule."
                    }
                    _ => "Token in the local macro pattern or expansion.",
                };
                return Some(markdown(
                    &format!("macro_rules! {}\n{name}", s.word(p - 1)),
                    note,
                ));
            }
            parent = s.parent(p);
        }
        // A local macro can take an identifier and declare a function with it.
        for (j, _) in s
            .tokens
            .iter()
            .enumerate()
            .filter(|&(j, _)| s.word(j) == name)
        {
            if let Some(p) = s.parent(j).filter(|&p| p >= 2 && s.word(p - 1) == "!") {
                let mac = s.word(p - 2);
                if names
                    .generated
                    .get(mac)
                    .is_some_and(|(_, role)| *role == "local macro")
                {
                    return Some(markdown(&format!("{mac}!(… {name} …)"),"Identifier supplied to this local macro. The editor does not run the expansion."));
                }
            }
        }
        None
    }
}
