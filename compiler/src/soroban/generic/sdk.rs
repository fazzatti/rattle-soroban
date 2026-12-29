//! SDK bounds can name a built-in guest type or a private implementation
//! in the same module. A local trait of the same name retains precedence.
use super::*;

pub(super) fn recognized(ns: &str, id: &str) -> bool {
    let module = match id {
        "Gen" | "GenLen" | "GenRange" | "Fill" | "Shuffle" | "ToShuffled" => "soroban_sdk::prng",
        "UnwrapOptimized" | "UnwrapInfallible" => "soroban_sdk::unwrap",
        "ToXdr" | "FromXdr" => "soroban_sdk::xdr",
        _ => return false,
    };
    ns.is_empty() || ns == module
}

fn private(names: &types::Names, id: &str) -> bool {
    names.local_traits.contains_key(id) && !names.sdk_extensions.contains(id)
}

pub(super) fn item(ty: &Ty, id: &str, names: &types::Names) -> Option<(&'static str, Type)> {
    if private(names, id) {
        return None;
    }
    let result = match (id, ty) {
        ("GenLen", Ty::Bytes) => ("Len", syn::parse_quote!(u32)),
        ("GenRange", Ty::U64) => ("RangeBound", syn::parse_quote!(u64)),
        ("ToShuffled", Ty::Vec(_)) => ("Shuffled", source_type(ty)),
        ("ToShuffled", _)
            if ty.data_name().is_some_and(|name| {
                names.record_clones.contains(name) && names.sdk_implementation("Shuffle", name)
            }) =>
        {
            ("Shuffled", source_type(ty))
        }
        (
            "UnwrapOptimized",
            Ty::Option(t) | Ty::LocalOption(t) | Ty::Result(t, _) | Ty::LocalResult(t, _),
        ) => ("Output", source_type(t)),
        ("UnwrapInfallible", Ty::LocalResult(t, e))
            if matches!(**e, Ty::ConversionError(types::ConversionKind::Infallible)) =>
        {
            ("Output", source_type(t))
        }
        ("FromXdr", _)
            if !ty
                .data_name()
                .is_some_and(|name| names.sdk_implementation(id, name)) =>
        {
            let t = source_type(ty);
            ("Error", syn::parse_quote!(<#t as FromXdr>::Error))
        }
        _ => return None,
    };
    Some(result)
}

// A blanket ToShuffled impl inherits the constraints of Shuffle. An
// explicit private implementation always checks its own generic header.
pub(super) fn check(ty: &Ty, id: &str, defs: &Defs) -> Res<()> {
    let names = &defs.names;
    let native = !private(names, id);
    let header = |tr: &str| {
        ty.data_name()
            .and_then(|name| names.local_traits.get(tr)?.get(name))
    };
    let implementation = header(id).or_else(|| {
        if native
            && id == "ToShuffled"
            && ty.data_name().is_some_and(|name| {
                names.record_clones.contains(name) && names.sdk_implementation("Shuffle", name)
            })
        {
            header("Shuffle")
        } else {
            None
        }
    });
    if let Some(g) = implementation {
        if let Some(args) = ty.generic_args() {
            let mut p = Parameters::in_scope(g, names)?;
            p.prefix(args)?;
            p.complete(defs)?;
        }
        return Ok(());
    }
    let valid = native
        && match id {
            "Gen" | "Fill" => {
                matches!(ty, Ty::U64 | Ty::BytesN(_))
                    || matches!(ty, Ty::Array(t,_) if **t==Ty::U8)
                    || id == "Fill"
                        && (ty == &Ty::Bytes || matches!(ty, Ty::Slice(t,_) if **t==Ty::U8))
            }
            "Shuffle" => matches!(ty, Ty::Vec(_)),
            "Topics" | "ConstructorArgs" => defs.sdk_argument_bound(ty),
            "FromXdr" => defs.sdk_val_bound(ty, "TryFromVal"),
            "ToXdr" => defs.sdk_val_bound(ty, "IntoVal"),
            _ => item(ty, id, names).is_some(),
        };
    if valid {
        Ok(())
    } else {
        Err(format!("{ty:?} does not implement {id}"))
    }
}
