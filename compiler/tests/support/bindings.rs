//! Exercise the parts of an imported interface that a client cannot call.
//! All probes are local test contracts. No OpenZeppelin code runs inside them.
use quote::ToTokens;
use std::fmt::Write;

pub fn probe(schema: &str) -> Option<String> {
    let (declarations, _) = schema.split_once("#[contractinterface]").unwrap();
    let mut source = declarations.to_owned();
    let mut index = 0;
    for item in syn::parse_file(schema).unwrap().items {
        match item {
            syn::Item::Struct(s) if s.attrs.iter().any(|a| a.path().is_ident("contractevent")) => {
                let mut params = vec![];
                let mut args = vec![];
                for (i, field) in s.fields.iter().enumerate() {
                    params.push(format!("v{i}: {}", field.ty.to_token_stream()));
                    args.push(format!("v{i}"));
                }
                let name = s.ident;
                let params = params.join(", ");
                let args = args.join(", ");
                writeln!(source, "#[contract] pub fn publish_{index}({params})\n    emits {{ {name}({args}) }}\n{{ {name}::emit({args}); }}").unwrap();
                index += 1;
            }
            syn::Item::Trait(t) => {
                for member in t.items {
                    if let syn::TraitItem::Fn(f) = member {
                        callback(&mut source, &f.sig);
                    }
                }
            }
            _ => {}
        }
    }
    (source.len() > declarations.len()).then_some(source)
}

fn callback(source: &mut String, sig: &syn::Signature) {
    if sig.ident != "__constructor" && sig.ident != "__check_auth" {
        return;
    }
    let mut types = vec![];
    let mut params = vec![];
    for arg in &sig.inputs {
        let syn::FnArg::Typed(p) = arg else { panic!() };
        types.push(p.ty.to_token_stream().to_string());
        params.push(p.pat.to_token_stream().to_string());
    }
    let ty = format!("({},)", types.join(", "));
    let args = format!("({},)", params.join(", "));
    let signature = sig.to_token_stream();
    if sig.ident == "__constructor" {
        // Read back the values in parameter order, including nested values.
        writeln!(
            source,
            r#"
#[instance] static Captured: {ty};
#[contract] pub {signature}
    modifies {{ Captured }}
    ensures {{ Captured == {args} }}
{{ Captured.set({args}); }}

#[contract] pub fn captured() -> {ty}
    reads {{ Captured }}
    ensures {{ result == Captured }}
{{ Captured.get() }}
"#
        )
        .unwrap();
    } else {
        // The host test preauthorizes precisely one invocation. There is
        // no method to issue an approval in the guest. Missing or mismatched
        // payloads, witnesses and authorization contexts fail closed.
        writeln!(
            source,
            r#"
#[temporary] static Approval: {ty};
#[contract] pub {signature}
    reads {{ Approval }}
    modifies {{ Approval }}
    traps_if {{ !Approval.has() }}
    ensures {{ old(Approval) == {args} }}
    ensures {{ !Approval.has() && result.is_ok() }}
{{
    ensure!(Approval.has(), 1);
    ensure!(Approval.get() == {args}, 2);
    Approval.remove();
    Ok(())
}}
"#
        )
        .unwrap();
    }
}
