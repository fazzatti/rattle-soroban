//! Parse fixed, full-word declarations in Alloy's sol! syntax directly.
//! Preserve declaration order. Solidity ABI positions do not follow the
//! alphabetical field order of Soroban contract types.
use super::*;

pub(super) struct Records(pub Vec<Item>);

// Alloy 1.3.1 represents a generated struct as a SolType tuple and
// implements the tuple traits through arity 60.
const MAX_FIELDS: usize = 60;

// A renamed sol! can precede its use declaration. Index the generated
// names from the shape of the invocation, then let the normal second
// pass resolve and validate the macro path and report malformed fields.
pub(super) fn index(input: ParseStream, names: &mut BTreeMap<String, String>) -> syn::Result<()> {
    let look = input.fork();
    look.parse::<Token![!]>()?;
    if let proc_macro2::TokenTree::Group(body) = look.parse()? {
        if let Ok(Records(entries)) = syn::parse2(body.stream()) {
            for item in entries {
                if let Item::Solidity(name, _) = item {
                    names.insert(name.clone(), name);
                }
            }
        }
    }
    Ok(())
}

impl Parse for Records {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut items = Vec::new();
        while !input.is_empty() {
            input.parse::<Token![struct]>()?;
            let name = input.parse::<Ident>()?;
            let body;
            braced!(body in input);
            let mut fields = Fields::new();
            while !body.is_empty() && fields.len() < MAX_FIELDS {
                let kind = body.parse::<Ident>()?;
                let ty = match kind.to_string().as_str() {
                    "bytes32" => Ty::SolBytes32,
                    "uint256" | "uint" => Ty::SolUint256,
                    _ => {
                        return Err(syn::Error::new(
                            kind.span(),
                            "sol! supports static bytes32 and uint256 fields",
                        ))
                    }
                };
                let id = body.parse::<Ident>()?;
                body.parse::<Token![;]>()?;
                if fields.iter().any(|(n, _)| id == n) {
                    return Err(syn::Error::new(id.span(), "duplicate sol! field"));
                }
                fields.push((id.to_string(), ty));
            }
            if fields.is_empty() || !body.is_empty() {
                return Err(syn::Error::new(
                    name.span(),
                    format!("declare 1 to {MAX_FIELDS} static fields per sol! struct"),
                ));
            }
            items.push(Item::Solidity(name.to_string(), fields));
        }
        if items.is_empty() {
            return Err(input.error("expected a struct declaration inside sol!"));
        }
        Ok(Self(items))
    }
}
