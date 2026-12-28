//! Import an SDK interface without loading or running its contract.
//! Only validated identifiers and known XDR types become source tokens.
use super::*;
use std::fmt::Write;
use stellar_xdr::{
    ScSpecEntry as Entry, ScSpecTypeDef as D, ScSpecUdtUnionCaseV0 as Case, StringM,
};
use wasmparser::{Parser, Payload};

mod reduce;

fn identifier<const N: u32>(s: &StringM<N>) -> Res<String> {
    let text = s.to_utf8_string().map_err(|e| e.to_string())?;
    name(&text, N as usize)?;
    if text == "gen" || syn::parse_str::<syn::Ident>(&text).is_err() {
        // Rust keywords are legal Soroban names. Accept the raw form
        // only if it parses as one identifier (excludes self, super, etc.).
        let raw = format!("r#{text}");
        if syn::parse_str::<syn::Ident>(&raw).is_ok() {
            return Ok(raw);
        }
        return Err(format!("unsupported interface identifier {text:?}"));
    }
    Ok(text)
}

fn type_name<const N: u32>(mode: Mode, s: &StringM<N>) -> Res<String> {
    let id = identifier(s)?;
    Ok(if mode == Mode::Client && Ty::simple(&id).is_some() {
        format!("Remote{id}")
    } else {
        id
    })
}

fn types(mode: Mode, ts: &[D]) -> Res<String> {
    Ok(ts
        .iter()
        .map(|t| ty(mode, t))
        .collect::<Res<Vec<_>>>()?
        .join(", "))
}

fn ty(mode: Mode, t: &D) -> Res<String> {
    Ok(match t {
        D::Error if mode == Mode::Interface => "soroban_sdk::Error".into(),
        D::Void => "()".into(),
        D::U32 | D::I32 | D::U64 | D::I64 | D::U128 | D::I128 | D::Bool => {
            format!("{t:?}").to_ascii_lowercase()
        }
        D::Udt(u) => type_name(mode, &u.name)?,
        D::BytesN(bytes) => format!("BytesN<{}>", bytes.n),
        D::Vec(v) => format!("Vec<{}>", ty(mode, &v.element_type)?),
        D::Map(m) => format!(
            "Map<{}, {}>",
            ty(mode, &m.key_type)?,
            ty(mode, &m.value_type)?
        ),
        D::Option(o) => format!("Option<{}>", ty(mode, &o.value_type)?),
        D::Result(r) => format!(
            "Result<{}, {}>",
            ty(mode, &r.ok_type)?,
            ty(mode, &r.error_type)?
        ),
        D::Tuple(tuple) => format!(
            "({}{})",
            types(mode, &tuple.value_types)?,
            if tuple.value_types.len() == 1 {
                ","
            } else {
                ""
            }
        ),
        _ => format!("{t:?}"),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Client,
    Interface,
}

fn declarations(entry: &Entry, mode: Mode, out: &mut String, methods: &mut String) -> Res<()> {
    // Remote types can be renamed inside a client. A local implementation
    // must keep the type names published by the original contract.
    if mode == Mode::Interface {
        let declared = match entry {
            Entry::UdtStructV0(s) => Some(&s.name),
            Entry::UdtUnionV0(u) => Some(&u.name),
            Entry::UdtEnumV0(e) => Some(&e.name),
            Entry::UdtErrorEnumV0(e) => Some(&e.name),
            _ => None,
        };
        if let Some(name) = declared {
            let id = identifier(name)?;
            if Ty::simple(&id).is_some()
                && !(id == "Error" && matches!(entry, Entry::UdtErrorEnumV0(_)))
            {
                return Err(format!(
                    "cannot preserve interface type {id} because it is a built-in"
                ));
            }
        }
    }
    match entry {
        Entry::FunctionV0(f) => {
            let id = identifier(&f.name.0)?;
            if mode == Mode::Client && id.starts_with("__") {
                return Ok(());
            }
            let mut args = vec![];
            for (i, arg) in f.inputs.iter().enumerate() {
                let name = if mode == Mode::Interface {
                    identifier(&arg.name)?
                } else {
                    identifier(&arg.name)
                        .ok()
                        .filter(|s| s != "result")
                        .unwrap_or_else(|| format!("arg_{i}"))
                };
                args.push(format!("{name}: {}", ty(mode, &arg.type_)?));
            }
            let result = match f.outputs.first() {
                Some(t) => format!(" -> {}", ty(mode, t)?),
                None => String::new(),
            };
            writeln!(methods, "    fn {id}({}){result};", args.join(", ")).unwrap();
            return Ok(());
        }
        Entry::UdtStructV0(s) => {
            if !s.fields.is_empty()
                && s.fields
                    .iter()
                    .enumerate()
                    .all(|(i, field)| field.name.as_slice() == i.to_string().as_bytes())
            {
                let fields = s
                    .fields
                    .iter()
                    .map(|f| ty(mode, &f.type_))
                    .collect::<Res<Vec<_>>>()?;
                writeln!(
                    out,
                    "#[contracttype]\nstruct {}({});\n",
                    type_name(mode, &s.name)?,
                    fields.join(", ")
                )
                .unwrap();
                return Ok(());
            }
            writeln!(
                out,
                "#[contracttype]\nstruct {} {{",
                type_name(mode, &s.name)?
            )
            .unwrap();
            for field in s.fields.iter() {
                writeln!(
                    out,
                    "    {}: {},",
                    identifier(&field.name)?,
                    ty(mode, &field.type_)?
                )
                .unwrap();
            }
        }
        Entry::UdtUnionV0(u) => {
            writeln!(
                out,
                "#[contracttype]\nenum {} {{",
                type_name(mode, &u.name)?
            )
            .unwrap();
            for v in u.cases.iter() {
                match v {
                    Case::VoidV0(v) => writeln!(out, "    {},", identifier(&v.name)?),
                    Case::TupleV0(v) => {
                        writeln!(
                            out,
                            "    {}({}),",
                            identifier(&v.name)?,
                            types(mode, &v.type_)?
                        )
                    }
                }
                .unwrap();
            }
        }
        Entry::UdtEnumV0(e) => {
            writeln!(
                out,
                "#[contracttype]\nenum {} {{",
                type_name(mode, &e.name)?
            )
            .unwrap();
            for v in e.cases.iter() {
                writeln!(out, "    {} = {},", identifier(&v.name)?, v.value).unwrap();
            }
        }
        Entry::UdtErrorEnumV0(e) => {
            writeln!(
                out,
                "#[contracterror]\nenum {} {{",
                type_name(mode, &e.name)?
            )
            .unwrap();
            for v in e.cases.iter() {
                writeln!(out, "    {} = {},", identifier(&v.name)?, v.value).unwrap();
            }
        }
        Entry::EventV0(_) if mode == Mode::Client => return Ok(()),
        Entry::EventV0(event) => {
            use stellar_xdr::{
                ScSpecEventDataFormat as Format, ScSpecEventParamLocationV0 as Location,
            };
            let mut prefixes = Vec::new();
            for topic in event.prefix_topics.iter() {
                let prefix = topic.0.to_utf8_string().map_err(|e| e.to_string())?;
                symbol(&prefix)?;
                prefixes.push(prefix);
            }
            let format = match event.data_format {
                Format::Map => "map",
                Format::Vec => "vec",
                Format::SingleValue => "single-value",
            };
            writeln!(
                out,
                "#[contractevent(topics = {prefixes:?}, data_format = \"{format}\")]\nstruct {} {{",
                identifier(&event.name)?
            )
            .unwrap();
            for field in event.params.iter() {
                let attr = if field.location == Location::TopicList {
                    "#[topic] "
                } else {
                    ""
                };
                writeln!(
                    out,
                    "    {attr}{}: {},",
                    identifier(&field.name)?,
                    ty(mode, &field.type_)?
                )
                .unwrap();
            }
        }
    }
    out.push_str("}\n\n");
    Ok(())
}

/// Generate a typed, editable contract client from a Stellar Wasm file.
/// Reserved host callbacks, events and documentation are not entry points.
pub fn client(wasm: &[u8], client_name: &str) -> Res<String> {
    Ok(generate(wasm, client_name, Mode::Client, None)?.0)
}

/// contractimport! renders the generated declarations again after adding
/// the SDK trait attributes. Return path diagnostics outside that syntax.
pub(crate) fn imported_source(wasm: &[u8], notes: &mut String) -> Res<String> {
    Ok(generate(wasm, "Contract", Mode::Interface, Some(notes))?.0)
}

/// An implementation contract in Rattle source and its independently
/// re-encoded contractspecv0. Documentation and library paths are omitted.
pub struct Interface {
    pub source: String,
    pub spec: Vec<u8>,
}

/// Preserve all exported signatures, including host callbacks, and events.
/// Parsing the generated declarations also checks type and name resolution.
pub fn interface(wasm: &[u8], interface_name: &str) -> Res<Interface> {
    let (source, defs) = generate(wasm, interface_name, Mode::Interface, None)?;
    let methods = defs
        .interfaces
        .iter()
        .map(|(key, sig)| (key.split_once("::").unwrap().1, sig));
    let spec = abi::specification(&defs, methods);
    Ok(Interface { source, spec })
}

fn generate(
    wasm: &[u8],
    client_name: &str,
    mode: Mode,
    import_notes: Option<&mut String>,
) -> Res<(String, Defs)> {
    name(client_name, 32)?;
    let mut out = "#![dialect(Rust)]\n#![soroban]\n\n".to_owned();
    let mut methods = String::new();
    let mut entries = vec![];
    for payload in Parser::new(0).parse_all(wasm) {
        let Payload::CustomSection(section) = payload.map_err(|e| e.to_string())? else {
            continue;
        };
        if section.name() != "contractspecv0" {
            continue;
        }
        entries.extend(artifact::entries(section.data())?);
    }
    if entries.is_empty() {
        return Err("no Soroban contract specification found".into());
    }
    reduce::names(
        &mut entries,
        import_notes.is_some(),
        import_notes.unwrap_or(&mut out),
    )?;
    let mut seen = BTreeSet::new();
    for entry in &entries {
        if seen.insert(entry) {
            declarations(entry, mode, &mut out, &mut methods)?
        }
    }
    match mode {
        Mode::Client => write!(
            out,
            "#[contractclient(name = \"{client_name}\")]\ntrait {client_name}Api {{\n{methods}}}\n"
        ),
        Mode::Interface => write!(
            out,
            "#[contractinterface]\ntrait {client_name} {{\n{methods}}}\n"
        ),
    }
    .unwrap();
    let (defs, _) = syn::parse_str::<parse::File>(&out)
        .map_err(|e| e.to_string())?
        .declarations()?;
    Ok((out, defs))
}
