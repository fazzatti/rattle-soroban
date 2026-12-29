//! Inherent value methods written as Type::method or <Type>::method.
//! Match the SDK receiver before using ordinary dot-call lowering. In
//! particular, never treat a similarly named local method as SDK syntax.
use super::*;
use syn::{ExprCall, ExprMethodCall, GenericArgument, PathArguments, PathSegment, Type};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Shared,
    Mutable,
    Value,
}

use Mode::*;

// SDK 30.1 Wasm inherent receiver methods. The number includes self.
// Static constructors, trait calls, clients and services retain their
// separate dispatch paths. Each row is a Cartesian product of names.
const METHODS: &[(&str, Mode, usize, &str)] = &[
    ("Address", Shared, 2, "require_auth_for_args"),
    (
        "Address",
        Shared,
        1,
        "require_auth executable exists to_string env as_val to_val to_payload",
    ),
    ("AddressPayload", Shared, 2, "to_address"),
    (
        "Bls12381Fp Bls12381Fp2 Bls12381G1Affine Bls12381G2Affine Bn254Fp Bn254G1Affine \
        Bn254G2Affine BytesN",
        Value,
        1,
        "into_bytes",
    ),
    (
        "Bls12381Fp",
        Shared,
        1,
        "to_bytes as_bytes to_array as_val to_val env map_to_g1",
    ),
    (
        "Bls12381Fp2",
        Shared,
        1,
        "to_bytes as_bytes to_array as_val to_val env map_to_g2",
    ),
    (
        "Bls12381Fr Bn254Fr",
        Shared,
        1,
        "env to_u256 as_u256 to_bytes as_val to_val inv",
    ),
    ("Bls12381Fr Bn254Fr", Shared, 2, "pow"),
    (
        "Bls12381G1Affine Bls12381G2Affine",
        Shared,
        1,
        "to_bytes as_bytes to_array as_val to_val env is_in_subgroup",
    ),
    (
        "Bls12381G1Affine Bls12381G2Affine",
        Shared,
        2,
        "checked_add",
    ),
    (
        "Bn254Fp Bn254G1Affine Bn254G2Affine",
        Shared,
        1,
        "to_bytes as_bytes to_array as_val to_val env",
    ),
    (
        "Bytes",
        Shared,
        1,
        "env as_val to_val is_empty len first first_unchecked last last_unchecked iter \
        to_buffer to_alloc_vec to_string",
    ),
    (
        "Bytes",
        Mutable,
        3,
        "set insert insert_from_bytes insert_from_array insert_from_slice copy_from_slice",
    ),
    (
        "Bytes",
        Shared,
        2,
        "get get_unchecked copy_into_slice slice",
    ),
    (
        "Bytes",
        Mutable,
        2,
        "remove remove_unchecked push_back append extend_from_array extend_from_slice",
    ),
    ("Bytes", Mutable, 1, "pop_back pop_back_unchecked"),
    (
        "BytesN",
        Shared,
        1,
        "env as_bytes to_bytes as_val to_val is_empty len first first_unchecked last \
        last_unchecked to_array iter",
    ),
    ("BytesN Map", Mutable, 3, "set"),
    ("BytesN", Shared, 2, "get get_unchecked copy_into_slice"),
    (
        "Duration",
        Shared,
        1,
        "env as_val to_val to_val_type to_seconds",
    ),
    ("Hash", Shared, 1, "to_bytes to_array as_val to_val"),
    (
        "I256",
        Shared,
        1,
        "env as_val to_val to_val_type to_i128 to_be_bytes",
    ),
    (
        "I256 U256",
        Shared,
        2,
        "add sub mul div rem_euclid pow shl shr checked_add checked_sub checked_mul \
        checked_pow checked_div checked_rem_euclid checked_shl checked_shr",
    ),
    (
        "Map",
        Shared,
        1,
        "env as_val to_val keys values is_empty len iter try_iter",
    ),
    (
        "Map",
        Shared,
        2,
        "contains_key get try_get get_unchecked try_get_unchecked",
    ),
    ("Map", Mutable, 2, "remove remove_unchecked"),
    ("Map Vec", Value, 1, "into_try_iter"),
    (
        "MuxedAddress",
        Shared,
        1,
        "address id env as_val to_val to_strkey",
    ),
    (
        "String",
        Shared,
        1,
        "env as_val to_val len is_empty to_bytes",
    ),
    ("String", Shared, 2, "copy_into_slice"),
    ("Symbol", Shared, 1, "as_val to_val to_symbol_val"),
    (
        "Timepoint",
        Shared,
        1,
        "env as_val to_val to_val_type to_unix",
    ),
    (
        "U256",
        Shared,
        1,
        "env as_val to_val to_val_type to_u128 to_be_bytes",
    ),
    (
        "Val",
        Value,
        1,
        "is_good get_payload get_tag is_object is_void is_true is_false",
    ),
    ("Val", Shared, 2, "shallow_eq"),
    (
        "Vec",
        Shared,
        1,
        "env as_val to_val to_vals first try_first first_unchecked try_first_unchecked last \
        try_last last_unchecked try_last_unchecked to_shuffled is_empty len concat iter \
        try_iter",
    ),
    (
        "Vec",
        Shared,
        2,
        "get try_get get_unchecked try_get_unchecked slice contains first_index_of \
        last_index_of binary_search",
    ),
    ("Vec", Mutable, 3, "set insert"),
    (
        "Vec",
        Mutable,
        2,
        "remove remove_unchecked push_front push_back append extend_from_array extend_from_slice",
    ),
    (
        "Vec",
        Mutable,
        1,
        "pop_front try_pop_front pop_front_unchecked try_pop_front_unchecked pop_back \
        try_pop_back pop_back_unchecked try_pop_back_unchecked shuffle",
    ),
];

struct Call<'a> {
    owner: PathSegment,
    method: &'a PathSegment,
    receiver: &'a E,
    mode: Mode,
}

fn single(ty: &Type) -> Option<&PathSegment> {
    match ty {
        Type::Path(p) if p.qself.is_none() && p.path.segments.len() == 1 => p.path.segments.first(),
        _ => None,
    }
}

impl Scope<'_> {
    fn value_call<'a>(&self, c: &'a ExprCall) -> Res<Option<Call<'a>>> {
        let E::Path(f) = borrows::strip(&c.func) else {
            return Ok(None);
        };
        let parts = &f.path.segments;
        let mut owner = match &f.qself {
            None if parts.len() == 2 => &parts[0],
            Some(q) if q.position == 0 && parts.len() == 1 => {
                let Some(o) = single(&q.ty) else {
                    return Ok(None);
                };
                o
            }
            _ => return Ok(None),
        };
        // Ordinary imports already have canonical owners. Also follow
        // concrete aliases without losing Vec items or a BytesN width.
        for _ in 0..48 {
            if !owner.arguments.is_none() {
                break;
            }
            let Some(next) = self
                .defs
                .names
                .aliases
                .get(&owner.ident.to_string())
                .and_then(single)
            else {
                break;
            };
            owner = next;
        }
        let name = owner.ident.to_string();
        if self.defs.types.contains_key(&name) {
            return Ok(None);
        }
        let method = parts.last().unwrap();
        let id = method.ident.to_string();
        let Some(&(_, mode, arity, _)) = METHODS.iter().find(|(owners, _, _, methods)| {
            owners.split_ascii_whitespace().any(|s| s == name)
                && methods.split_ascii_whitespace().any(|s| s == id)
        }) else {
            return Ok(None);
        };
        count(&id, c.args.len(), arity)?;
        let arg = borrows::strip(&c.args[0]);
        let alias = path(arg)
            .ok()
            .and_then(|key| self.names.get(&key))
            .is_some_and(|(slot, _)| self.aliases.contains_key(slot));
        let receiver = match (mode, arg) {
            (Shared | Mutable, E::Reference(r)) if r.mutability.is_some() => {
                if mode == Shared && matches!(borrows::strip(&r.expr), E::Path(_)) {
                    self.writable(&r.expr)?;
                }
                borrows::strip(&r.expr)
            }
            (Shared, E::Reference(r)) => borrows::strip(&r.expr),
            (Shared | Mutable, _) if alias => arg,
            (Shared, _) if self.reference_depth(arg) != 0 => arg,
            (Value, _)
                if !alias && self.reference_depth(arg) == 0 && !matches!(arg, E::Reference(_)) =>
            {
                arg
            }
            _ => {
                return Err(format!(
                    "wrong receiver for {name}::{id}, expected {}",
                    match mode {
                        Shared => "&self",
                        Mutable => "&mut self",
                        Value => "self",
                    }
                ))
            }
        };
        if !method.arguments.is_none()
            && !matches!(
                id.as_str(),
                "to_buffer" | "extend_from_array" | "insert_from_array"
            )
        {
            return Err(format!("{name}::{id} takes no method type arguments"));
        }
        Ok(Some(Call {
            owner: owner.clone(),
            method,
            receiver,
            mode,
        }))
    }

    // Both dot syntax and explicit receivers arrive here before updating
    // the binding. Validate the fixed array without evaluating its elements,
    // so index and payload expressions still run once, in source order.
    pub(in crate::soroban::frontend) fn accepts_update_parameters(
        &self,
        m: &ExprMethodCall,
    ) -> Res<bool> {
        let Some(params) = &m.turbofish else {
            return Ok(true);
        };
        let arity = match m.method.to_string().as_str() {
            "extend_from_array" => 1,
            "insert_from_array" => 2,
            _ => return Ok(false),
        };
        let owner = match self.receiver_type(&m.receiver).as_ref().map(boxed::target) {
            Some(Ty::Bytes) => "Bytes",
            Some(Ty::Vec(_)) if arity == 1 => "Vec",
            _ => return Ok(false),
        };
        let id = format!("{owner}::{}", m.method);
        count(&id, m.args.len(), arity)?;
        let actual = self.array_argument(&m.args[arity - 1], owner == "Bytes")?;
        let matching = params.args.len() == 1
            && match &params.args[0] {
                GenericArgument::Const(n) => unsigned(n).ok() == Some(actual),
                GenericArgument::Type(Type::Infer(_)) => true,
                _ => false,
            };
        if !matching {
            return Err(format!("{id} needs a matching array length of {actual}"));
        }
        Ok(true)
    }

    pub(in crate::soroban::frontend) fn associated_value_call(
        &mut self,
        c: &ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(call) = self.value_call(c)? else {
            return Ok(None);
        };
        let id = call.method.ident.to_string();
        if let Some(ty) = self.receiver_type(call.receiver) {
            call.validate(self, &ty, call.digest(self))?;
            let method = ExprMethodCall {
                attrs: c.attrs.clone(),
                receiver: Box::new(call.receiver.clone()),
                dot_token: Default::default(),
                method: call.method.ident.clone(),
                turbofish: match &call.method.arguments {
                    PathArguments::AngleBracketed(args) => Some(args.clone()),
                    _ => None,
                },
                paren_token: c.paren_token,
                args: c.args.iter().skip(1).cloned().collect(),
            };
            return self.expr(&E::MethodCall(method), hint).map(Some);
        }
        // Evaluate a temporary exactly once, in receiver position. Do
        // not lower an unknown place as a detached mutable value.
        if call.mode == Mutable || !call.method.arguments.is_none() {
            return Err(format!("bind the receiver before calling {id}"));
        }
        let value = self.expr(call.receiver, None)?;
        call.validate(self, &value.ty, self.is_digest(&value))?;
        self.method(value, &id, c.args.iter().skip(1).collect(), hint)
            .map(Some)
    }

    // Lexical handles must never cause a receiver computation to vanish.
    // Only a named value can supply an Env without emitting any code.
    pub(super) fn qualified_env(&self, c: &ExprCall) -> bool {
        let Some(call) = self.value_call(c).ok().flatten() else {
            return false;
        };
        call.method.ident == "env" && path(call.receiver).is_ok() && call.known(self)
    }

    pub(in crate::soroban::frontend) fn qualified_iterator<'a>(
        &self,
        c: &'a ExprCall,
    ) -> Option<(&'a E, bool)> {
        let call = self.value_call(c).ok()??;
        if !matches!(
            call.method.ident.to_string().as_str(),
            "iter" | "try_iter" | "into_try_iter"
        ) || !call.known(self)
        {
            return None;
        }
        Some((call.receiver, call.method.ident != "iter"))
    }
}

impl Call<'_> {
    fn digest(&self, scope: &Scope<'_>) -> bool {
        path(self.receiver)
            .ok()
            .and_then(|key| scope.names.get(&key))
            .is_some_and(|(slot, _)| scope.digests.contains_key(slot))
    }

    fn known(&self, scope: &Scope<'_>) -> bool {
        scope
            .receiver_type(self.receiver)
            .is_some_and(|ty| self.validate(scope, &ty, self.digest(scope)).is_ok())
    }

    fn validate(&self, scope: &Scope<'_>, actual: &Ty, digest: bool) -> Res<()> {
        let owner = &self.owner;
        let name = owner.ident.to_string();
        let bare = owner.arguments.is_none();
        let matches = match name.as_str() {
            "Hash" => {
                digest
                    && (bare
                        || parse::digest_annotation(&syn::parse_quote!(#owner), &scope.defs.names))
            }
            "BytesN" if digest => false,
            "BytesN" if bare => matches!(actual, Ty::BytesN(_)),
            "Vec" if bare => matches!(actual, Ty::Vec(_)),
            "Map" if bare => matches!(actual, Ty::Map(..)),
            _ => scope.local_type(&syn::parse_quote!(#owner))? == *actual,
        };
        if !matches {
            return Err(format!(
                "{}::{} has the wrong SDK receiver type ({actual:?})",
                name, self.method.ident
            ));
        }
        Ok(())
    }
}
