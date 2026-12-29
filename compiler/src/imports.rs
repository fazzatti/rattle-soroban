//! Expand the SDK's two file macros once before parsing a source. Only read
//! regular Wasm files in the chosen workspace. Neither the typed compiler
//! nor proof replay resolves files or executes guest code at build time.
use proc_macro2::{TokenStream, TokenTree};
use std::{collections::BTreeSet, ops::Range, path::PathBuf};
use syn::parse::{discouraged::Speculative, ParseStream, Parser};
type BuildResult<T> = Result<T, Box<dyn std::error::Error>>;
use quote::ToTokens;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::{Component, Path},
};
use syn::{punctuated::Punctuated, spanned::Spanned, Expr, Item, Lit, Macro, MetaNameValue, Token};

const MAX_WASM: usize = 1024 * 1024;
const MAX_EMBEDDED: usize = 4 * MAX_WASM;

#[derive(Default)]
struct Uses(Vec<(Range<usize>, Macro, bool)>);

fn is(m: &Macro, name: &str) -> bool {
    let parts = &m.path.segments;
    (parts.len() == 1 || parts.len() == 2 && parts[0].ident == "soroban_sdk")
        && parts.last().unwrap().ident == name
}

// The annotated dialect has clauses inside function headers. Scan
// token trees rather than parsing it as Rust or searching comments/strings.
// Do not enter unrecognized macros or try to execute a procedural macro.
impl Uses {
    fn collect(&mut self, stream: TokenStream, depth: usize) -> syn::Result<()> {
        (|input: ParseStream| {
            if depth > 128 {
                return Err(input.error("SDK import nesting is too deep"));
            }
            while !input.is_empty() {
                // A named definition is not a syn::Macro invocation.
                // Its arms include inactive code and token placeholders.
                // Only embed explicit SDK calls outside local definitions.
                if input.peek(syn::Ident) && input.peek2(Token![!]) && input.peek3(syn::Ident) {
                    let look = input.fork();
                    if look.parse::<syn::Ident>()? == "macro_rules" {
                        look.parse::<Token![!]>()?;
                        look.parse::<syn::Ident>()?;
                        look.parse::<proc_macro2::Group>()?;
                        input.advance_to(&look);
                        continue;
                    }
                }
                if input.peek(syn::Ident) || input.peek(Token![::]) {
                    let look = input.fork();
                    if let Ok(m) = look.parse::<Macro>() {
                        input.advance_to(&look);
                        let import = is(&m, "contractimport");
                        if import || is(&m, "contractfile") {
                            let mut range = m.span().byte_range();
                            if import && input.peek(Token![;]) {
                                range.end = input.parse::<Token![;]>()?.span.byte_range().end;
                            }
                            self.0.push((range, m, import));
                        }
                        continue;
                    }
                }
                if let TokenTree::Group(g) = input.parse()? {
                    self.collect(g.stream(), depth + 1)?;
                }
            }
            Ok(())
        })
        .parse2(stream)
    }
}

fn arguments(m: &Macro, import: bool) -> BuildResult<(String, Option<String>)> {
    let pairs = m.parse_body_with(Punctuated::<MetaNameValue, Token![,]>::parse_terminated)?;
    let (mut file, mut hash) = (None, None);
    for pair in pairs {
        let target = if pair.path.is_ident("file") && file.is_none() {
            &mut file
        } else if pair.path.is_ident("sha256") && hash.is_none() {
            &mut hash
        } else {
            return Err("Expected unique file and sha256 arguments.".into());
        };
        if let Expr::Lit(syn::ExprLit {
            lit: Lit::Str(s), ..
        }) = pair.value
        {
            *target = Some(s.value());
        } else {
            return Err("Use string literals for file and sha256.".into());
        }
    }
    if !import && hash.is_none() {
        return Err("contractfile! requires a sha256 digest.".into());
    }
    Ok((file.ok_or("Expected a file argument.")?, hash))
}

fn read(root: &Path, folder: &Path, file: &str) -> BuildResult<(PathBuf, Vec<u8>)> {
    // Paths in SDK macros start at CARGO_MANIFEST_DIR, not at a nested
    // source module. A sibling build under the selected workspace is OK.
    let mut path = folder.to_path_buf();
    for part in Path::new(file).components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => {
                path.push(name);
                if fs::symlink_metadata(&path)?.is_symlink() {
                    return Err("Imported Wasm must not traverse symlinks.".into());
                }
            }
            Component::ParentDir if path != root => {
                path.pop();
            }
            _ => {
                return Err(
                    "Keep SDK file imports relative and inside the selected workspace.".into(),
                )
            }
        }
    }
    if !path.is_file() || !path.canonicalize()?.starts_with(root) {
        return Err("Expected a regular Wasm file inside the selected workspace.".into());
    }
    let mut data = vec![];
    fs::File::open(&path)?
        .take((MAX_WASM + 1) as u64)
        .read_to_end(&mut data)?;
    if data.len() > MAX_WASM || !wasmparser::Parser::is_core_wasm(&data) {
        return Err("Expected a core Wasm module of at most 1 MiB.".into());
    }
    wasmparser::Validator::new().validate_all(&data)?;
    Ok((path, data))
}

// SDK 30 generates one public Contract trait, usable by both caller and
// implementer. The argument builder includes constructors, while the
// client omits reserved host callbacks during normal service resolution.
fn declarations(bytes: &[u8]) -> BuildResult<String> {
    let mut src = String::new();
    let declarations = crate::soroban::imported_source(bytes, &mut src)?;
    for mut item in syn::parse_file(&declarations)?.items {
        if let Item::Trait(t) = &mut item {
            t.vis = syn::parse_quote!(pub);
            t.attrs = vec![
                syn::parse_quote!(#[contractargs(name="Args")]),
                syn::parse_quote!(#[contractclient(name="Client")]),
            ];
            for member in &mut t.items {
                if let syn::TraitItem::Fn(method) = member {
                    // ScSpecFunctionV0 omits the implicit environment.
                    method
                        .sig
                        .inputs
                        .insert(0, syn::parse_quote!(env: soroban_sdk::Env));
                }
            }
        }
        src.push_str(&item.to_token_stream().to_string());
        src.push('\n');
    }
    Ok(src)
}

/// Expand explicit contractfile! and contractimport! uses relative to a
/// package directory in a caller-selected workspace. The resulting source
/// is self-contained. The paths are the inputs to protect from overwriting.
/// In-memory compile() itself performs no file lookup.
pub fn embed_contract_files(
    mut src: String,
    root: &Path,
    folder: &Path,
) -> BuildResult<(String, BTreeSet<PathBuf>)> {
    let mut files = BTreeSet::new();
    if !src.contains("contractfile") && !src.contains("contractimport") {
        return Ok((src, files));
    }
    let workspace = root.canonicalize()?;
    let package = folder.canonicalize()?;
    if !package.starts_with(&workspace) {
        return Err("Select a package inside the SDK import workspace.".into());
    }
    let mut uses = Uses::default();
    uses.collect(src.parse()?, 0)?;
    let mut total = 0;
    for (range, m, import) in uses.0.into_iter().rev() {
        let (file, hash) = arguments(&m, import)?;
        let (path, data) =
            read(&workspace, &package, &file).map_err(|e| format!("Cannot import {file}. {e}"))?;
        files.insert(path);
        total += data.len();
        if total > MAX_EMBEDDED {
            return Err("A source may embed up to 4 MiB of Wasm imports.".into());
        }
        let digest = format!("{:x}", Sha256::digest(&data));
        if hash.is_some_and(|expected| expected != digest) {
            return Err(format!("sha256 does not match {file}. Found {digest}.").into());
        }
        let bytes = proc_macro2::Literal::byte_string(&data);
        let replacement = if import {
            let types = declarations(&data)?;
            format!(
                "// Imported contract SHA-256 {digest}\n{types}pub const WASM: &[u8] = {bytes};\n"
            )
        } else {
            bytes.to_string()
        };
        src.replace_range(range, &replacement);
    }
    Ok((src, files))
}
