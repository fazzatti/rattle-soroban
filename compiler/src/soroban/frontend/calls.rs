use super::*;
use syn::{punctuated::Punctuated, Token};

// The SDK generates clients and argument tuples from the same trait.
fn token(method: &str, interface: &str) -> Res<(Vec<Ty>, Ty)> {
    use Ty::*;
    Ok(match method {
        "transfer" => (vec![Address, MuxedAddress, I128], Void),
        "transfer_from" => (vec![Address, Address, Address, I128], Void),
        "approve" => (vec![Address, Address, I128, U32], Void),
        "balance" => (vec![Address], I128),
        "allowance" => (vec![Address, Address], I128),
        "burn" => (vec![Address, I128], Void),
        "burn_from" => (vec![Address, Address, I128], Void),
        "decimals" => (vec![], U32),
        "name" | "symbol" => (vec![], String),
        _ if matches!(interface, "token::TokenClient" | "TokenArgs") => {
            let kind = if interface == "TokenArgs" {
                "Args"
            } else {
                "Client"
            };
            return Err(format!(
                "unknown Token{kind} method {method}. Use StellarAsset{kind} for administration"
            ));
        }
        "mint" | "clawback" => (vec![Address, I128], Void),
        "trust" => (vec![Address], Void),
        "authorized" => (vec![Address], Bool),
        "set_authorized" => (vec![Address, Bool], Void),
        "admin" => (vec![], Address),
        "set_admin" => (vec![Address], Void),
        _ => return Err(format!("unknown token function {method}")),
    })
}

fn intrinsic(id: &str) -> &str {
    match id {
        "sequence" | "ledger_sequence" => "get_ledger_sequence",
        "timestamp" | "ledger_timestamp" => "get_ledger_timestamp",
        "protocol_version" => "get_ledger_version",
        "network_id" => "get_ledger_network_id",
        "current_contract_address" => "get_current_contract_address",
        "max_live_until_ledger" => "get_max_live_until_ledger",
        "extend_ttl" => "extend_current_contract_instance_and_code_ttl",
        "authorize_as_current_contract" => "authorize_as_curr_contract",
        "get_delegated_signers" => "get_delegated_signers_for_current_auth_check",
        "delegate_auth" => "delegate_account_auth",
        "sha256" => "compute_hash_sha256",
        "keccak256" => "compute_hash_keccak256",
        "ed25519_verify" => "verify_sig_ed25519",
        "secp256r1_verify" => "verify_sig_ecdsa_secp256r1",
        "secp256k1_recover" => "recover_key_ecdsa_secp256k1",
        "serialize" => "serialize_to_bytes",
        "deserialize" => "deserialize_from_bytes",
        "random_bytes" => "prng_bytes_new",
        "random_range" => "prng_u64_in_inclusive_range",
        "shuffle" => "prng_vec_shuffle",
        _ => id,
    }
}

pub(super) fn host_expr(id: &str, args: Vec<Expr>, ty: Ty) -> Expr {
    Expr::call(Op::Host(id.into()), args, ty)
}

pub(super) fn token_builder(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix("soroban_sdk::token::")
        .or_else(|| id.strip_prefix("token::"))
        .unwrap_or(id)
        .split_once("::")
        .filter(|(owner, _)| matches!(*owner, "TokenArgs" | "StellarAssetArgs"))
}

fn argument_types(sig: &Signature) -> Vec<Ty> {
    sig.args.iter().map(|(_, t)| t.clone()).collect()
}

impl Scope<'_> {
    pub(super) fn slot(&mut self, slot: &str, id: &str, args: Args) -> Res<Expr> {
        let (wire, def) = self.slot_info(slot).unwrap();
        let mut params = def.keys.clone();
        let ret = match id {
            "get" => def.value.clone(),
            "read" if self.spec => def.value.clone(),
            "get_or" => {
                params.push(def.value.clone());
                def.value.clone()
            }
            "set" => {
                params.push(def.value.clone());
                Ty::Void
            }
            "has" => Ty::Bool,
            "remove" if def.layout != KeyLayout::Executable => Ty::Void,
            "extend_ttl" if def.domain != 2 => {
                params.extend([Ty::U32, Ty::U32]);
                Ty::Void
            }
            "extend_ttl_v2" if def.domain != 2 => {
                params.extend([Ty::U32, Ty::U32, Ty::U32]);
                Ty::Void
            }
            _ => return Err(format!("invalid storage operation {slot}.{id}")),
        };
        let inputs = self.many(id, &args, &params)?;
        Ok(Expr::call(Op::Storage(wire, id.into()), inputs, ret))
    }

    fn host(&mut self, id: &str, args: Args, hint: Option<&Ty>) -> Res<Expr> {
        let (_, _, _, inputs, raw) = host::get(id)?;
        count(id, args.len(), inputs.len())?;
        let mut values = vec![];
        for (e, abi) in args.iter().zip(*inputs) {
            let ty = host::ty(abi);
            let v = self.expr(
                e,
                if ty == Ty::Val
                    && matches!(
                        e,
                        E::Lit(syn::ExprLit {
                            lit: syn::Lit::Str(_),
                            ..
                        })
                    )
                {
                    Some(&Ty::String)
                } else if matches!(ty, Ty::Val | Ty::Vec(_) | Ty::Map(..)) {
                    None
                } else {
                    Some(&ty)
                },
            )?;
            // The host serializes a Val. Use the same wire representation as
            // ToXdr so a shorthand call and its SDK postcondition agree.
            if id == "serialize_to_bytes" {
                values.push(self.convert_sdk(v, Ty::Val, false)?);
                continue;
            }
            if *abi == "ExecutableTagObject" && v.ty == Ty::String {
                values.push(host_expr("create_executable_tag", vec![v], Ty::Val));
                continue;
            }
            v.ty.wire_safe()?;
            if !host::accepts(&v.ty, abi) {
                return Err(format!("{id} expected {abi}, got {:?}", v.ty));
            }
            values.push(v)
        }
        if id == "get_delegated_signers_for_current_auth_check" {
            if matches!(hint, Some(Ty::Vec(t)) if **t == Ty::Val) {
                return Ok(host_expr(id, values, hint.unwrap().clone()));
            }
            return Ok(host_expr(id, values, Ty::Vec(Box::new(Ty::Address))));
        }
        // Shuffle preserves the element type. It cannot be used as an
        // unchecked conversion between unrelated vectors or tuples.
        if id == "prng_vec_shuffle" {
            let ty = values[0].ty.clone();
            if !matches!(ty, Ty::Vec(_)) {
                return Err("shuffle requires a vector".into());
            }
            return Ok(host_expr(id, values, ty));
        }
        let mut ret = host::ty(raw);
        if let Some(t) = hint.filter(|t| host::accepts(t, raw)) {
            ret = t.clone();
        } else if matches!(
            id,
            "compute_hash_sha256"
                | "compute_hash_keccak256"
                | "get_ledger_network_id"
                | "upload_wasm"
        ) {
            ret = Ty::BytesN(32);
        }
        // A caller-supplied SDK object is not a private buffer. In
        // particular, a VecObject can be a tuple on either side of the
        // call. Its high word names an object, never an array length.
        // Keep raw edits and reads on their exact host error paths.
        // Raw linear-memory imports have their own page barriers.
        let op = if matches!(id, "map_new" | "map_put")
            || (id.starts_with("vec_") || id.starts_with("bytes_")) && !id.contains("linear_memory")
        {
            Op::ExplicitHost(id.into())
        } else {
            Op::Host(id.into())
        };
        // A raw getter returns a Val on the wire. Preserve the declared
        // element type or emit a checked downcast for a dynamic collection.
        // A caller's return annotation alone is not evidence of its tag.
        let element = match (id, values.first().map(|v| &v.ty)) {
            ("map_key_by_pos", Some(Ty::Map(k, _))) => Some(k),
            ("map_get" | "map_val_by_pos", Some(Ty::Map(_, v))) => Some(v),
            ("vec_get" | "vec_front" | "vec_back", Some(Ty::Vec(t))) => Some(t),
            _ => None,
        };
        if let Some(element) = element {
            let ty = *element.clone();
            let downcast = ty == Ty::Val && ret != Ty::Val;
            let value = Expr::call(op, values, ty);
            return Ok(if downcast {
                Expr::call(Op::Convert, vec![value], ret)
            } else {
                value
            });
        }
        Ok(Expr::call(op, values, ret))
    }

    pub(super) fn error(&self, e: &E) -> Res<Op> {
        if let Ok(v) = unsigned(e) {
            return Ok(Op::Guard(Some(v), None));
        }
        let name = path(e)?;
        if let Some((ty, case)) = name.split_once("::") {
            if let Some(Data::Enum(codes, true)) = self.defs.types.get(ty) {
                if let Some(&n) = codes.get(case) {
                    return Ok(Op::Guard(Some(n), Some(ty.to_owned())));
                }
            }
        }
        Err(format!("expected a contract error code, got {name}"))
    }

    pub(super) fn mac(&mut self, m: &syn::Macro, hint: Option<&Ty>) -> Res<Expr> {
        if format::recognizes(&m.path) {
            return self.format_text(m);
        }
        if heap::is_vec(&m.path) {
            return self.heap_literal(m, hint);
        }
        let name = m.path.get_ident().ok_or("unknown macro")?.to_string();
        if name == "matches" {
            return self.matches(m);
        }
        let inputs = m
            .parse_body_with(Punctuated::<E, Token![,]>::parse_terminated)
            .map_err(|e| e.to_string())?;
        let mut args = inputs.iter().collect::<Args>();
        // SDK 30 still exports this deprecated two-expression macro.
        // Keep the Rattle shorthand for panic_with_error! separate.
        if name == "panic_error" {
            if args.len() != 2 || inputs.trailing_punct() {
                return Err("use panic_error!(&env, error)".into());
            }
            self.require_env(Some(args[0]))?;
            return self.fail(args[1], hint);
        }
        if matches!(
            name.as_str(),
            "vec" | "map" | "panic_with_error" | "assert_with_error" | "bytes" | "bytesn"
        ) && args.first().is_some_and(|e| self.is_env(e))
        {
            args.remove(0);
            if matches!(&*name, "bytes" | "bytesn") {
                return self.sdk_bytes(&name, &args);
            }
        }
        match name.as_str() {
            // Deprecated by the SDK. Its test-only body is absent in
            // production guests and does not evaluate the environment.
            "assert_in_contract" => {
                count(&name, args.len(), 1)?;
                Ok(Expr::void())
            }
            "debug_assert" | "debug_assert_eq" | "debug_assert_ne" | "log" => {
                self.debug_only(&name, &args)
            }
            "assert_eq" | "assert_ne" => self.compare_assertion(&name, &args),
            "panic" => self.panic_value(&args, hint),
            "assert" if args.len() > 2 => {
                let test = self.expr(args[0], Some(&Ty::Bool))?;
                self.assertion(&name, test, &args[1..])
            }
            "require" | "ensure" | "assert" | "assert_with_error"
                if (1..=2).contains(&args.len()) =>
            {
                if name == "assert_with_error" && (args.len() != 2 || inputs.len() != 3) {
                    return Err("use assert_with_error!(&env, condition, error)".into());
                }
                let test = self.expr(args[0], Some(&Ty::Bool))?;
                let op = if name == "assert"
                    && (args.len() == 1
                        || matches!(
                            args[1],
                            E::Lit(syn::ExprLit {
                                lit: syn::Lit::Str(_),
                                ..
                            })
                        )) {
                    Op::Assert
                } else if args.len() == 1 {
                    Op::Guard(Some(1), None)
                } else if name == "assert_with_error" {
                    if let Ok(op) = self.error(args[1]) {
                        op
                    } else {
                        // The SDK macro evaluates its error only on failure.
                        let fail = self.fail(args[1], None)?;
                        return Ok(expr::select(test, Expr::void(), fail));
                    }
                } else {
                    self.error(args[1])?
                };
                Ok(Expr::call(op, vec![test], Ty::Void))
            }
            "fail" | "panic_with_error" if args.len() == 1 => self.fail(args[0], hint),
            "symbol_short" if args.len() == 1 => {
                if !matches!(args[0], E::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) if s.value().len() <= 9)
                {
                    return Err("symbol_short! needs a literal of at most 9 characters. Use Symbol::new(&env, ...) for longer names".into());
                }
                self.expr(args[0], Some(&Ty::Symbol))
            }
            "symbol" if args.len() == 1 => self.expr(args[0], Some(&Ty::Symbol)),
            "vec" | "map" | "bytes" | "bytesn" => self.collection(&name, args, hint),
            _ => Err(format!("unknown macro or wrong argument count for {name}!")),
        }
    }

    pub(super) fn fail(&mut self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.fail_as(e, hint, None)
    }

    pub(super) fn fail_as(
        &mut self,
        e: &E,
        hint: Option<&Ty>,
        declared: Option<&syn::Type>,
    ) -> Res<Expr> {
        let mut args = vec![Expr::literal(Ty::Bool, 0)];
        let op = if let Ok(op) = self.error(e) {
            if let Some(ty) = declared {
                let expected = self.defs.names.parse(ty)?;
                if !matches!(&op,Op::Guard(_,Some(name)) if expected==Ty::Named(name.clone())) {
                    return Err("wrong panic_with_error type argument".into());
                }
            }
            op
        } else {
            let error = self.service_argument(e, declared)?;
            if !error.ty.contract_error(self.defs) {
                return Err(
                    "expected a contract error code, #[contracterror] value or SDK Error".into(),
                );
            }
            let name = match &error.ty {
                Ty::Named(name) => Some(name.clone()),
                _ => None,
            };
            args.push(error);
            Op::Guard(None, name)
        };
        Ok(Expr::call(op, args, hint.cloned().unwrap_or(Ty::Void)))
    }

    pub(super) fn call(&mut self, id: &str, mut args: Args, hint: Option<&Ty>) -> Res<Expr> {
        if let Some(law) = id.strip_prefix("rattle::proof::") {
            if !self.spec {
                return Err("proof functions are only available in verification clauses".into());
            }
            let expression = self.law_predicate(law, &args)?;
            self.expanded_predicates
                .push(format!("{law} = {}", rules::generated(&expression)));
            return self.expr(&expression, hint);
        }
        if self.spec
            && matches!(id, "old" | "response" | "live_until")
            && (self.defs.functions.contains_key(id) || self.defs.helpers.contains_key(id))
        {
            return Err(format!(
                "ambiguous proof intrinsic {id}. Rename the local function."
            ));
        }
        let id = self.qualified_method(id, &mut args)?.unwrap_or(id);
        let id = match id.split_once("::") {
            Some((ns, method)) if self.owns(ns, method) => method,
            _ => id,
        };
        if self.defs.helpers.contains_key(id) {
            if self.defs.environments.contains_key(id) {
                self.require_env(args.first().copied())?;
                args.remove(0);
            }
            return self.helper(id, args);
        }
        if let Some(sig) = self.defs.functions.get(id) {
            if id == "__constructor" || id == "__check_auth" {
                return Err(format!("cannot call reserved entry {id}"));
            }
            if self.defs.environments.contains_key(id) {
                self.require_env(args.first().copied())?;
                args.remove(0);
            }
            let sig = sig.rust_call(id, self.defs)?;
            let values = self.rust_arguments(id, &args, &sig.args)?;
            let mut code: Code = values.into_iter().flat_map(|v| v.code).collect();
            let ty = sig.ret.clone();
            code.push(self.instances.rust_invoke(id, sig));
            return Ok(Expr { ty, code });
        }
        if let Some(name) = id.strip_prefix("soroban_sdk::Error::").or_else(|| {
            id.strip_prefix("Error::")
                .filter(|_| !self.defs.types.contains_key("Error"))
        }) {
            return self.sdk_error(name, &args);
        }
        if !self.defs.types.contains_key("AddressPayload") {
            if let Some(v) = self.payload_call(id, &args)? {
                return Ok(v);
            }
        }
        if let Some((ns, method)) = id.split_once("::") {
            if let Some(fields) = self.defs.names.solidity.get(ns) {
                if method == "abi_decode" {
                    return self.sol_decode(ns, fields, args);
                }
            }
            if let Some(kind) = Wrapper::parse(ns) {
                return self.wrapper(kind, method, args);
            }
        }
        let core = id
            .strip_prefix("core::")
            .or_else(|| id.strip_prefix("std::"))
            .unwrap_or(id);
        if let Some(id) = core.strip_prefix("str::") {
            return self.str_function(id, args, hint);
        }
        if let Some(id) = core.strip_prefix("mem::") {
            return self.mem_call(id, &args);
        }
        if let Some(op @ ("min" | "max")) = core.strip_prefix("cmp::") {
            count(op, args.len(), 2)?;
            let left = self.expr(args[0], hint)?;
            let right = self.expr(args[1], Some(&left.ty))?;
            return self.arithmetic(op, left, right);
        }
        if let Some(id) = id.strip_prefix("xdr::int128_helpers::") {
            return self.xdr_helper(id, &args);
        }
        if let Some((owner, method)) = id
            .rsplit_once("::")
            .filter(|(_, name)| name.starts_with("spec_xdr"))
        {
            let owner = if owner == "Self" {
                self.associated.as_deref().unwrap_or(owner)
            } else {
                owner
            };
            let bytes = if let Some(data) = self.sdk_spec(owner, method) {
                Some(data.to_vec())
            } else {
                self.defs.generated_spec(owner, method)?
            };
            if let Some(bytes) = bytes {
                count(id, args.len(), 0)?;
                let n = bytes.len() as u32;
                return Ok(Expr::call(Op::Data(bytes), vec![], Ty::BytesN(n))
                    .array_view(Ty::Array(Box::new(Ty::U8), n)));
            }
        }
        if let Some(sig) = self.defs.builders.get(id) {
            return self.argument_tuple(id, &args, argument_types(sig));
        }
        if let Some((kind, method)) = token_builder(id) {
            let (types, _) = token(method, kind)?;
            return self.argument_tuple(id, &args, types);
        }
        if let Some(name) = id.strip_suffix("::default") {
            count(id, args.len(), 0)?;
            if name == "Default" || (name == "Option" && matches!(hint, Some(Ty::Option(_)))) {
                return self
                    .defs
                    .default_value(hint.ok_or("provide the target type of Default::default")?);
            }
            // A contract's own error enum can also be named Error.
            let ty = Ty::local_primitive(name)
                .filter(|_| !self.defs.enum_defaults.contains_key(name))
                .unwrap_or_else(|| self.defs.names.record(name));
            return self.defs.default_value(&ty);
        }
        if let Some(method) = id
            .strip_prefix("soroban_sdk::")
            .unwrap_or(id)
            .strip_prefix("Val::")
        {
            return self.val_constructor(method, &args);
        }
        if matches!(
            id,
            "core::array::from_fn" | "array::from_fn" | "std::array::from_fn"
        ) {
            count(id, args.len(), 1)?;
            let Some(Ty::Array(_, n)) = hint else {
                return Err("annotate the array returned by from_fn".into());
            };
            return self.array_generate(None, *n, args[0], hint);
        }
        if id == "live_until" && self.spec && args.len() == 1 {
            if let E::Index(ix) = args[0] {
                let name = path(&ix.expr)?;
                if let Some((wire, slot)) = self.slot_info(&name) {
                    if slot.domain != 2 && slot.keys.len() == 1 {
                        let key = slot.keys[0].clone();
                        return Ok(Expr::call(
                            Op::Storage(wire, "live_until".into()),
                            vec![self.expr(&ix.index, Some(&key))?.expect(&key)?],
                            Ty::U32,
                        ));
                    }
                }
            }
            return Err("live_until expects a persistent or temporary table entry".into());
        }
        if id == "old" && self.spec && args.len() == 1 {
            let v = self.expr(args[0], hint)?;
            return Ok(Expr::one(v.ty, Step::Old(v.code)));
        }
        if id == "response" && self.spec && args.len() == 1 {
            let index = if let E::Path(p) = args[0] {
                let name = p
                    .path
                    .get_ident()
                    .ok_or("expected a response label")?
                    .to_string();
                *self.response_names.get(&name).ok_or_else(|| {
                    format!("unknown response label {name}. Name an earlier calls declaration.")
                })?
            } else {
                unsigned(args[0])? as usize
            };
            let t = self
                .responses
                .get(index)
                .ok_or("response needs an earlier calls clause")?;
            return Ok(Expr::one(t.clone(), Step::Response(index)));
        }
        if id == "Symbol::short" {
            count(id, args.len(), 1)?;
            return self.short_symbol(args[0]);
        }
        if id == "String::from_slice" {
            // SDK 30 retains this hidden, deprecated alias of from_str.
            count(id, args.len(), 2)?;
            self.service_receiver("Env", args[0])?;
            if matches!(
                args[1],
                E::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(_),
                    ..
                })
            ) {
                return self.expr(args[1], Some(&Ty::String));
            }
            let text = self.expr(args[1], None)?;
            if !matches!(text.ty, Ty::Text(_)) {
                return Err("String::from_slice expects &str".into());
            }
            return text.expect(&Ty::String);
        }
        if matches!(
            id,
            "Vec::from_array"
                | "Vec::from_slice"
                | "Map::from_array"
                | "Bytes::from_array"
                | "Bytes::from_slice"
                | "BytesN::from_array"
        ) {
            count(id, args.len(), 2)?;
            self.require_env(Some(args[0]))?;
            if id == "Vec::from_slice" {
                return self.sdk_vec_slice(args[1], hint);
            }
            let kind = match id.split_once("::").unwrap().0 {
                "Vec" => "vec",
                "Map" => "map",
                "Bytes" => "bytes",
                _ => "bytesn",
            };
            return self.array_input(kind, args[1], hint, true);
        }
        if matches!(
            id,
            "Symbol::new"
                | "String::from_str"
                | "Address::from_str"
                | "MuxedAddress::from_str"
                | "Vec::new"
                | "Map::new"
                | "Bytes::new"
                | "I256::min_value"
                | "I256::max_value"
                | "U256::min_value"
                | "U256::max_value"
                | "U256::from_parts"
                | "I256::from_parts"
                | "U256::from_be_bytes"
                | "I256::from_be_bytes"
                | "Duration::from_seconds"
                | "Timepoint::from_unix"
                | "U256::from_u128"
                | "I256::from_i128"
                | "U256::from_u32"
                | "I256::from_i32"
        ) && args.first().is_some_and(|e| self.is_env(e))
        {
            args.remove(0);
        }
        match (id, args.as_slice(), hint) {
            ("Some" | "Option::Some", [e], _) => {
                let target = hint.filter(|t| matches!(t, Ty::Option(_) | Ty::LocalOption(_)));
                let v = self.expr(e, target.map(|ty| outcomes::parts(ty).unwrap().0))?;
                let ty = target.cloned().unwrap_or_else(|| v.ty.clone().optional());
                ty.valid(self.defs)?;
                return Ok(outcomes::wrap(v, &ty));
            }
            ("Ok" | "Result::Ok", [e], Some(t @ (Ty::Result(ok, _) | Ty::LocalResult(ok, _)))) => {
                let v = self.expr(e, Some(ok))?;
                return Ok(outcomes::wrap(v, t));
            }
            (
                "Err" | "Result::Err",
                [e],
                Some(t @ (Ty::Result(_, err) | Ty::LocalResult(_, err))),
            ) => {
                let error = self.expr(e, Some(err))?;
                return Ok(outcomes::absent(Some(error), t));
            }
            ("Vec::new", [], Some(t @ Ty::Vec(_))) => {
                if !self.defs.contracts.is_empty() {
                    self.defs.collection_safe(t)?;
                }
                return Ok(host_expr("vec_new", vec![], t.clone()));
            }
            ("Map::new", [], Some(t @ Ty::Map(..))) => {
                if !self.defs.contracts.is_empty() {
                    self.defs.collection_safe(t)?;
                }
                return Ok(host_expr("map_new", vec![], t.clone()));
            }
            ("Bytes::new", [], _) => return Ok(host_expr("bytes_new", vec![], Ty::Bytes)),
            ("Duration::from_seconds" | "Timepoint::from_unix", [e], _) => {
                let to = if id.starts_with("Timepoint") {
                    Ty::Timepoint
                } else {
                    Ty::Duration
                };
                return Ok(Expr::call(
                    Op::Convert,
                    vec![self.expr(e, Some(&Ty::U64))?],
                    to,
                ));
            }
            (
                "Address::from_string"
                | "Address::from_str"
                | "Address::from_string_bytes"
                | "MuxedAddress::from_str"
                | "MuxedAddress::from_string_bytes"
                | "MuxedAddress::from_string"
                | "Address::from_strkey"
                | "MuxedAddress::from_strkey",
                [e],
                _,
            ) => {
                let (host, ty) = if id.starts_with("Address") {
                    ("strkey_to_address", Ty::Address)
                } else {
                    ("strkey_to_muxed_address", Ty::MuxedAddress)
                };
                let input = if id.ends_with("_bytes") {
                    Ty::Bytes
                } else {
                    Ty::String
                };
                return Ok(host_expr(host, vec![self.expr(e, Some(&input))?], ty));
            }
            ("MuxedAddress::from_address", [e], _) => {
                return self.expr(e, Some(&Ty::Address))?.expect(&Ty::MuxedAddress);
            }
            ("BytesN::from_bytes", [e], Some(t @ Ty::BytesN(_))) => {
                return Ok(Expr::call(
                    Op::Convert,
                    vec![self.expr(e, Some(&Ty::Bytes))?],
                    t.clone(),
                ));
            }
            ("String::from_bytes", [env, data], _) => {
                self.service_receiver("Env", env)?;
                // Soroban String::from_bytes copies all octets, including
                // malformed UTF-8. Rust str::from_utf8 checks remain separate.
                let bytes = self.native_slice(data, Ty::U8)?.array_view(Ty::Bytes);
                return Ok(host_expr("bytes_to_string", vec![bytes], Ty::String));
            }
            ("String::from_bytes", [e], _) if self.defs.contracts.is_empty() => {
                return Ok(host_expr(
                    "bytes_to_string",
                    vec![self.expr(e, Some(&Ty::Bytes))?],
                    Ty::String,
                ));
            }
            ("U256::from_be_bytes" | "I256::from_be_bytes", [e], _) => {
                let (host, ty) = if id.starts_with('U') {
                    ("u256_val_from_be_bytes", Ty::U256)
                } else {
                    ("i256_val_from_be_bytes", Ty::I256)
                };
                return Ok(host_expr(host, vec![self.expr(e, Some(&Ty::Bytes))?], ty));
            }
            ("U256::from_parts" | "I256::from_parts", _, _) => {
                return self.host(
                    if id.starts_with('U') {
                        "obj_from_u256_pieces"
                    } else {
                        "obj_from_i256_pieces"
                    },
                    args,
                    hint,
                );
            }
            (
                "U256::min_value" | "I256::min_value" | "U256::max_value" | "I256::max_value",
                [],
                _,
            ) => {
                let ty = if id.starts_with('U') {
                    Ty::U256
                } else {
                    Ty::I256
                };
                let (min, max) = ty.bounds();
                return Ok(Expr::literal(
                    ty,
                    if id.contains("min") { min } else { max },
                ));
            }
            ("Symbol::new", [e], _) => {
                // Keep compile-time validation for literal names. SDK
                // conversion of a runtime str instead validates its bytes.
                if matches!(borrows::strip(e), E::Lit(_)) {
                    return self.expr(e, Some(&Ty::Symbol));
                }
                let source = owned_text::view(self.expr(e, None)?);
                return match source.ty {
                    Ty::Text(_) => self.convert_sdk(source, Ty::Symbol, false),
                    _ => source.expect(&Ty::Symbol),
                };
            }
            ("String::from_str", [e], _) => return self.expr(e, Some(&Ty::String)),
            _ => {}
        }
        let (ns, method) = id.split_once("::").unwrap_or((id, ""));
        if let Some(event) =
            self.defs.events.get(ns).filter(|_| {
                matches!(method, "emit" | "publish") || (self.spec && method.is_empty())
            })
        {
            let types = event
                .fields
                .iter()
                .map(|(_, t)| t.clone())
                .collect::<Vec<_>>();
            return Ok(Expr::call(
                Op::Event(ns.into()),
                self.many(id, &args, &types)?,
                Ty::Void,
            ));
        }
        if let Some(Data::TupleStruct(fields)) = self.defs.types.get(id) {
            let ty = self.defs.names.record(id).local(self.defs);
            let types = fields
                .iter()
                .map(|(_, t)| self.defs.record_member(&ty, t))
                .collect::<Vec<_>>();
            return Ok(Expr::call(
                Op::Pack(vec![]),
                self.many(id, &args, &types)?,
                ty,
            ));
        }
        if let Some(Data::Union(cases)) = self.defs.types.get(ns) {
            let fields = cases
                .get(method)
                .ok_or_else(|| format!("unknown variant {id}"))?;
            let ty = Ty::Named(ns.into()).local(self.defs);
            let values =
                if id == "ContractExecutable::Wasm" && fields.as_slice() == [Ty::BytesN(32)] {
                    count(id, args.len(), 1)?;
                    vec![self.executable_hash(args[0])?]
                } else {
                    let types = fields
                        .iter()
                        .map(|t| self.defs.record_member(&ty, t))
                        .collect::<Vec<_>>();
                    self.many(id, &args, &types)?
                };
            return Ok(Expr::call(Op::Variant(method.into()), values, ty));
        }
        if ns == "env" && matches!(method, "invoke_contract" | "try_invoke_contract") {
            let params = [Ty::Address, Ty::Symbol, Ty::Vec(Box::new(Ty::Val))];
            let values = self.many(id, &args, &params)?;
            let fallible = method.starts_with("try_");
            // Ordinary calls check fixed widths inside a selected
            // Option, Result or tuple. SDK containers stay lazy. A
            // try_call leaves the word untouched until the success arm.
            let bytes = hint
                .filter(|_| !fallible)
                .and_then(|t| t.client_bytes().map(|wire| (t, wire)));
            let custom = hint.filter(|t| !fallible && self.defs.guest_read(t));
            let ret = if fallible {
                Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error))
            } else if custom.is_some() {
                Ty::Val
            } else if let Some((_, wire)) = &bytes {
                wire.clone()
            } else {
                hint.cloned().unwrap_or(Ty::Val)
            };
            ret.require_abi_width()?;
            let external = Expr::call(
                Op::External(Invocation {
                    method: None,
                    fallible,
                    output: ret.clone(),
                }),
                values,
                ret,
            );
            if let Some(ty) = custom {
                return self.convert_sdk(external, ty.clone(), false);
            }
            return Ok(match bytes {
                Some((t, _)) if !self.spec => external.array_view(t.clone()),
                _ => external,
            });
        }
        if matches!(
            ns,
            "host" | "env" | "ledger" | "crypto" | "deployer" | "prng" | "xdr" | "custom_account"
        ) {
            return self.host(
                if ns == "host" {
                    method
                } else {
                    intrinsic(method)
                },
                args,
                hint,
            );
        }
        if ns == "token" {
            return self.client_method(ns, method, args, None);
        }
        if ns == "char" {
            return self.char_function(method, args, hint);
        }
        if let Some(t) = Ty::local_primitive(ns).filter(|t| t.integer().is_some()) {
            // Ordinary From calls have already resolved through the Rust or
            // SDK trait implementation. The named constructors below take
            // exactly the integer type given by their suffix.
            if matches!(
                method,
                "from_u32" | "from_i32" | "from_u64" | "from_i64" | "from_i128" | "from_u128"
            ) && args.len() == 1
            {
                let src = self.expr(
                    args[0],
                    Ty::simple(method.trim_start_matches("from_")).as_ref(),
                )?;
                if matches!((&src.ty, &t), (Ty::I32, Ty::I256) | (Ty::U32, Ty::U256)) {
                    if let [Step::Call(Call {
                        op: Op::Literal(n), ..
                    })] = &*src.code
                    {
                        return Ok(Expr::literal(t, n));
                    }
                }
                return Ok(Expr::call(Op::Convert, vec![src], t));
            }
            if t.primitive() {
                if let Some(value) = self.integer_function(&t, method, &args)? {
                    return Ok(value);
                }
                // Also accept the Rust associated-function spelling, e.g.
                // u64::checked_add(x, y), without an implicit receiver.
                if let Some((receiver, rest)) = args.split_first() {
                    let x = self.expr(receiver, Some(&t))?;
                    return self.method(x, method, rest.to_vec(), hint);
                }
            }
        }
        Err(format!("unknown function {id}"))
    }

    fn argument_tuple(&mut self, id: &str, args: &Args, types: Vec<Ty>) -> Res<Expr> {
        let values = self.many(id, args, &types)?;
        Ok(if types.is_empty() {
            Expr::void()
        } else {
            Expr::call(Op::Pack(vec![]), values, Ty::Tuple(types))
        })
    }

    pub(super) fn client_method(
        &mut self,
        ns: &str,
        method: &str,
        args: Args,
        target: Option<Expr>,
    ) -> Res<Expr> {
        let id = format!("{ns}::{method}");
        let (method, fallible) = match method.strip_prefix("try_") {
            Some(m) if !self.defs.clients.contains_key(&id) => (m, true),
            _ => (method, false),
        };
        let client = self.defs.clients.get(&format!("{ns}::{method}"));
        if matches!(ns, "token" | "token::TokenClient") || client.is_some() {
            let (mut types, ret) = if let Some(sig) = client {
                (argument_types(sig), sig.ret.clone())
            } else {
                token(method, ns)?
            };
            let generated = target.is_some();
            let invoke_error = client.and_then(|sig| sig.client_error(self.defs));
            let wire = client.and_then(|sig| sig.client_wire_reply(self.defs));
            let inputs = types
                .iter()
                .map(|t| client.and_then(|sig| sig.client_input(t, self.defs)))
                .collect::<Vec<_>>();
            if !generated
                && (invoke_error.is_some() || wire.is_some() || inputs.iter().any(Option::is_some))
            {
                return Err(format!(
                    "use {ns}::new with a generated client for local SDK conversions"
                ));
            }
            let mut operands = vec![];
            let values = if let Some(target) = target {
                count(&id, args.len(), types.len())?;
                // Rust evaluates the receiver and every actual argument
                // before entering the generated method. A private IntoVal
                // may read or write storage, even on a try_* call. Save
                // the operands first and encode them once in source order.
                let capture = inputs.contains(&Some(Ty::Val));
                let mut values = vec![if capture {
                    self.save(target, &mut operands)
                } else {
                    target
                }];
                for ((arg, ty), input) in args.iter().zip(&types).zip(inputs) {
                    let encode = input == Some(Ty::Val);
                    let value = match input {
                        Some(Ty::String) => {
                            let text = self.expr(arg, None)?;
                            if !matches!(text.ty, Ty::Text(_))
                                || matches!(borrows::strip(arg), E::Index(_))
                            {
                                return Err(format!("{id} expected a borrowed &str"));
                            }
                            text.expect(&Ty::String)?
                        }
                        Some(Ty::Bytes) => self.native_slice(arg, Ty::U8)?.array_view(Ty::Bytes),
                        Some(Ty::Val) | None => self.expr(arg, Some(ty))?,
                        Some(wire) => self.expr(arg, Some(ty))?.array_view(wire),
                    };
                    let value = if capture {
                        self.save(value, &mut operands)
                    } else {
                        value
                    };
                    values.push(if encode {
                        self.convert_sdk(value, Ty::Val, false)?
                    } else {
                        value
                    });
                }
                values
            } else {
                types.insert(0, Ty::Address);
                self.many(&id, &args, &types)?
            };
            // An alias of Result<T,E> is the entire successful payload
            // for SDK clients, so try_* uses the default SDK Error. Keep
            // the Rattle static shorthand's original wire-level behavior.
            let unpack = if generated {
                client.is_some_and(|sig| sig.client_result)
            } else {
                fallible
            };
            let (value, error) = match ret {
                Ty::Result(ok, err) | Ty::LocalResult(ok, err) if unpack => {
                    (*ok, invoke_error.unwrap_or(*err))
                }
                ty => (ty, Ty::Error),
            };
            let ret = match (generated, fallible) {
                (true, true) => Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error)),
                (false, true) => Ty::Result(Box::new(value.clone()), Box::new(Ty::Error)),
                (_, false) => wire.clone().unwrap_or_else(|| value.clone()),
            };
            let call = Expr::call(
                Op::External(Invocation {
                    method: Some(method.into()),
                    fallible,
                    output: ret.clone(),
                }),
                values,
                ret,
            );
            let call = pattern::append(operands, call);
            return if generated && fallible && !self.spec {
                self.attempted(call, value, error)
            } else if !fallible && !self.spec && wire == Some(Ty::Val) {
                // Preserve the raw response in a calls clause. The body
                // decodes once and traps if the client's FromVal fails.
                self.convert_sdk(call, value, false)
            } else if !fallible && !self.spec && wire.is_some() {
                // The wire check has validated tag and length on every
                // present payload. None has the same representation.
                Ok(call.array_view(value))
            } else {
                Ok(call)
            };
        }
        Err(format!("unknown function {id}"))
    }

    pub(super) fn method(
        &mut self,
        recv: Expr,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        use Ty::*;
        let ty = recv.ty.clone();
        if id == "borrow" && args.is_empty() {
            if let Some(target) = hint.filter(|t| self.defs.borrowable(&recv.ty, t)) {
                return self.borrow_as(recv, target);
            }
        }
        if (matches!(ty, Text(_)) || ty.string_storage())
            && matches!(id, "replace" | "replacen" | "repeat")
        {
            return self.allocate_text(recv, id, args, None);
        }
        if args.is_empty() {
            match id {
                "to_string" if matches!(ty, Text(_) | Char | Bool) || ty.string_storage() => {
                    return self.own_value(recv)
                }
                "to_owned" if matches!(ty, Text(_) | OwnedText) => return self.own_value(recv),
                "to_owned" if matches!(ty, BoxedText | CowText) => return Ok(recv),
                _ => {}
            }
        }
        if matches!(ty, HeapMap(..) | HeapSet(_)) {
            return self.tree_method(recv, id, args);
        }
        if matches!(ty, SolStruct(_)) && id == "abi_encode" {
            count(id, args.len(), 0)?;
            return Ok(recv.array_view(HeapVec(Box::new(U8))));
        }
        let id = match id {
            "unwrap_optimized" => "unwrap",
            "expect_optimized" => "expect",
            "first" => "front",
            "last" => "back",
            "first_unchecked" => "front_unchecked",
            "last_unchecked" => "back_unchecked",
            _ => id,
        };
        let args = if matches!(id, "into_val" | "to_xdr") && args.len() == 1 && self.is_env(args[0])
        {
            vec![]
        } else {
            args
        };
        if id == "to_xdr" {
            count(id, args.len(), 0)?;
            // The SDK blanket implementation serializes the IntoVal
            // representation, including local options, slices and arrays.
            let wire = self.convert_sdk(recv, Val, false)?;
            return Ok(host_expr("serialize_to_bytes", vec![wire], Bytes));
        }
        if id == "clone" && args.is_empty() {
            return Ok(recv);
        }
        if let BytesBuffer(capacity) = ty {
            return match (id, args.as_slice()) {
                ("as_slice" | "borrow", []) => Ok(recv.array_view(Slice(Box::new(U8), capacity))),
                _ => Err(format!(
                    "use as_slice() to access a BytesBuffer before {id}"
                )),
            };
        }
        if matches!(ty, Boxed(_) | Pinned(_)) {
            if id == "into_vec" && boxed::slice_type(&ty) {
                count(id, args.len(), 0)?;
                let item = boxed::target(&ty).sequence().unwrap().0;
                return Ok(recv.array_view(heap::ty(item)));
            }
            return self.method(boxed::peel(recv), id, args, hint);
        }
        if let Some(out) = self.ordering_method(&recv, id, &args)? {
            return Ok(out);
        }
        if matches!(ty, NonZero(_)) {
            return self.nonzero_method(recv, id, args, hint);
        }
        if ty.arithmetic_wrapper().is_some() {
            return self.word_method(recv, id, args);
        }
        if ty == Error && matches!(id, "get_code" | "is_type" | "is_code") {
            return self.error_query(recv, id, &args);
        }
        if ty == ParseIntError && id == "kind" {
            count(id, args.len(), 0)?;
            return Ok(recv.array_view(IntErrorKind));
        }
        if id == "escape_ascii" || id == "utf8_chunks" {
            return Err(
                "consume the escaped byte or UTF-8 chunk iterator with a loop or a terminal".into(),
            );
        }
        if ty == Surrogate && id == "unpaired_surrogate" {
            count(id, args.len(), 0)?;
            return Ok(recv.array_view(Ty::U16));
        }
        if ty == Char {
            return self.char_method(recv, id, args);
        }
        if ty.string_storage() || ty == FromUtf8Error {
            return self.owned_method(recv, id, args, hint);
        }
        if matches!(ty, Text(_) | Utf8Chunk(_) | Utf8Error) {
            return self.text_method(recv, id, args, hint);
        }
        if let BinaryHeap(t) = ty {
            return match id {
                "peek" => self.array_method(recv, "front", args, hint),
                "len" | "is_empty" => self.array_method(recv, id, args, hint),
                "as_slice" if args.is_empty() => Ok(recv.array_view(Ty::Slice(t, u32::MAX))),
                _ => Err(format!("unsupported BinaryHeap operation {id}")),
            };
        }
        if matches!(ty, HeapList(_)) {
            if !matches!(id, "len" | "is_empty" | "front" | "back") {
                return Err(format!("unsupported LinkedList operation {id}"));
            }
            return self.array_method(recv, id, args, hint);
        }
        if matches!(ty, HeapDeque(_)) {
            if !matches!(
                id,
                "len" | "is_empty" | "front" | "back" | "get" | "get_unchecked"
            ) {
                return Err(format!("unsupported VecDeque operation {id}"));
            }
            return self.array_method(recv, id, args, hint);
        }
        if matches!(ty, Array(..) | Slice(..) | HeapVec(_)) {
            return self.array_method(recv, id, args, hint);
        }
        if let Curve(kind) = ty {
            return self.wrapper_method(kind, recv, id, args);
        }
        if let Some(v) = self.combinator(&recv, id, &args, hint, views::View::Owned)? {
            return Ok(v);
        }
        if matches!(
            (&ty, id),
            (
                Vec(_) | Map(..),
                "try_get"
                    | "try_get_unchecked"
                    | "try_first"
                    | "try_first_unchecked"
                    | "try_last"
                    | "try_last_unchecked"
            )
        ) {
            return self.try_lookup(recv, id, args);
        }
        // SDK get/first/last unwrap the conversion Result only. The
        // checked forms still return None without decoding when absent.
        if matches!(&ty, Vec(t) | Map(_, t) if self.defs.guest_item(t)) {
            let lookup = match id {
                "get" => Some("try_get"),
                "get_unchecked" => Some("try_get_unchecked"),
                "front" => Some("try_first"),
                "front_unchecked" => Some("try_first_unchecked"),
                "back" => Some("try_last"),
                "back_unchecked" => Some("try_last_unchecked"),
                _ => None,
            };
            if let Some(lookup) = lookup {
                let reply = self.try_lookup(recv, lookup, args)?;
                return self.method(reply, "unwrap", vec![], hint);
            }
        }
        if let (Vec(t), "binary_search", [key]) = (&ty, id, args.as_slice()) {
            let value = self.search_argument(key, t)?;
            return self.search(recv, value);
        }
        if let (Result(_, error), "unwrap_err", []) = (&ty, id, args.as_slice()) {
            return Ok(Expr::call(Op::UnwrapError, vec![recv], *error.clone()));
        }
        if let (Option(t) | LocalOption(t), "ok_or", [e]) = (&ty, id, args.as_slice()) {
            let hint = hint.and_then(outcomes::parts).and_then(|(_, e)| e);
            let error = self.expr(e, hint)?;
            let ret = (**t).clone().outcome(Some(&error.ty), self.defs);
            ret.valid(self.defs)?;
            // ok_or evaluates its argument even when the option is present.
            let mut code = vec![];
            let value = self.save(recv, &mut code);
            let error = self.save(error, &mut code);
            let test = outcomes::present(&value);
            let inner = outcomes::get(&value, t);
            let yes = outcomes::wrap(inner, &ret);
            let no = outcomes::absent(Some(error), &ret);
            code.extend(expr::branch(test, yes, no)?.code);
            return Ok(Expr { ty: ret, code });
        }
        if outcomes::packed(&ty) {
            return self.packed_method(recv, id, args);
        }
        if let Option(t) | Result(t, _) = &ty {
            match (id, args.as_slice()) {
                ("is_some" | "is_ok", []) => return Ok(Expr::call(Op::IsSome, vec![recv], Bool)),
                ("is_none" | "is_err", []) => {
                    return self.arithmetic(
                        "==",
                        Expr::call(Op::IsSome, vec![recv], Bool),
                        Expr::literal(Bool, 0),
                    )
                }
                ("unwrap", []) => {
                    let mut value = recv;
                    // A checked narrowing immediately unwrapped has the
                    // same trap semantics as the direct checked conversion.
                    if let Some(Step::Call(c)) = value.code.last_mut() {
                        if matches!(c.op, Op::Optional(Optional::Narrow(_))) {
                            c.op = Op::Convert;
                            c.ret = *t.clone();
                            value.ty = *t.clone();
                            return Ok(value);
                        }
                    }
                    return Ok(Expr::call(Op::Unwrap, vec![value], *t.clone()));
                }
                ("unwrap_or_default", []) => {
                    let fallback = self.defs.default_value(t)?;
                    if combinators::allocation_free_default(&fallback) {
                        return Ok(Expr::call(Op::Or, vec![recv, fallback], *t.clone()));
                    }
                    // The success arm must not allocate the unused default.
                    let mut code = vec![];
                    let item = self.save(recv, &mut code);
                    return Ok(pattern::append(
                        code,
                        expr::select(outcomes::present(&item), outcomes::get(&item, t), fallback),
                    ));
                }
                ("unwrap_or", [e]) => {
                    return Ok(Expr::call(
                        Op::Or,
                        vec![recv, self.expr(e, Some(t))?],
                        *t.clone(),
                    ))
                }
                _ => {}
            }
        }
        if ty.primitive() {
            if let Some(value) = self.primitive_method(&recv, id, &args)? {
                return Ok(value);
            }
        }
        if let (Some(_), [v]) = (ty.integer(), args.as_slice()) {
            let op = match id {
                "min" | "max" => id,
                "add" | "checked_add" => "+",
                "sub" | "checked_sub" => "-",
                "mul" | "checked_mul" => "*",
                "div" | "checked_div" => "/",
                "rem" | "checked_rem" if ty.primitive() => "%",
                "rem_euclid" | "checked_rem_euclid" => "rem_euclid",
                "shl" | "checked_shl" => "<<",
                "shr" | "checked_shr" => ">>",
                _ => "",
            };
            if !op.is_empty() {
                let rhs = self.expr(v, Some(if matches!(op, "<<" | ">>") { &U32 } else { &ty }))?;
                if id.starts_with("checked_") {
                    return Ok(Expr::optional(
                        Optional::Arithmetic(op.into()),
                        vec![recv, rhs],
                    ));
                }
                return self.arithmetic(op, recv, rhs);
            }
        }
        match (&ty, id, args.as_slice()) {
            (U256, "to_u128", []) | (I256, "to_i128", []) => {
                let narrow = if ty == U256 { U128 } else { I128 };
                return Ok(Expr::optional(Optional::Narrow(narrow), vec![recv]));
            }
            (Vec(_), "to_vals", []) => {
                return Ok(Expr::call(Op::Convert, vec![recv], Vec(Box::new(Val))))
            }
            (Vec(_) | Bytes, "slice", [range]) => return self.sdk_slice(recv, range),
            (Vec(_) | Map(..) | Bytes | BytesN(_) | String | Symbol, "is_empty", []) => {
                let size = self.method(recv, "len", vec![], Some(&U32))?;
                return self.arithmetic("==", size, Expr::literal(U32, 0));
            }
            (Vec(t), "first_index_of" | "last_index_of" | "contains", [e]) => {
                let search = if id == "last_index_of" {
                    "vec_last_index_of"
                } else {
                    "vec_first_index_of"
                };
                let index = host_expr(
                    search,
                    vec![recv, self.search_argument(e, t)?],
                    Option(Box::new(U32)),
                );
                return if id == "contains" {
                    Ok(Expr::call(Op::IsSome, vec![index], Bool))
                } else {
                    Ok(index)
                };
            }
            (Vec(_) | Bytes | BytesN(_), "get" | "front" | "back", _) | (Map(..), "get", _) => {
                let name = format!(
                    "{}_{}",
                    match ty {
                        Map(..) => "map",
                        Vec(_) => "vec",
                        _ => "bytes",
                    },
                    id
                );
                let (n, elem) = match &ty {
                    Map(k, t) => (*k.clone(), *t.clone()),
                    Vec(t) => (U32, *t.clone()),
                    _ => (U32, self.byte_item_type()),
                };

                let mut inputs = vec![recv];
                let types = if id == "get" { vec![n] } else { vec![] };
                inputs.extend(self.collection_args(id, &args, &types)?);
                let value = Expr::optional(Optional::Lookup(name, elem), inputs);
                value.ty.valid(self.defs)?;
                return Ok(value);
            }
            _ => {}
        }
        let (host, params, ret) = match (&ty, id) {
            (Address, "require_auth") => ("require_auth", vec![], Void),
            (Address, "require_auth_for_args") => {
                ("require_auth_for_args", vec![Vec(Box::new(Val))], Void)
            }
            (Address, "to_string" | "to_strkey") => ("address_to_strkey", vec![], String),
            (Address, "exists") if args.is_empty() => {
                let executable =
                    host_expr("get_address_executable", vec![recv], Option(Box::new(Val)));
                return Ok(Expr::call(Op::IsSome, vec![executable], Bool));
            }
            (Address, "executable") if !self.defs.contracts.is_empty() => {
                let inner = if self.defs.origins.sdk_type("Executable") {
                    Named("Executable".into())
                } else {
                    Val
                };
                ("get_address_executable", vec![], Option(Box::new(inner)))
            }
            (Address, "executable") => ("get_address_executable", vec![], Val),
            (MuxedAddress, "address") => ("get_address_from_muxed_address", vec![], Address),
            (MuxedAddress, "id") => ("get_id_from_muxed_address", vec![], Option(Box::new(U64))),
            (MuxedAddress, "to_strkey") => ("muxed_address_to_strkey", vec![], String),
            (String, "len") => ("string_len", vec![], U32),
            (String, "as_bytes") if args.is_empty() => {
                if let [Step::Call(Call {
                    op: Op::Data(data), ..
                })] = recv.code.as_slice()
                {
                    return Ok(Expr::call(
                        Op::Data(data.clone()),
                        vec![],
                        BytesN(data.len() as u32),
                    ));
                }
                ("string_to_bytes", vec![], Bytes)
            }
            (String, "to_bytes") => ("string_to_bytes", vec![], Bytes),
            (Symbol, "len") => ("symbol_len", vec![], U32),
            (Bytes | BytesN(_), "to_string") => ("bytes_to_string", vec![], String),
            (Bytes | BytesN(_), "len") => ("bytes_len", vec![], U32),
            (Bytes | BytesN(_), "get_unchecked") => ("bytes_get", vec![U32], U32),
            (Bytes | BytesN(_), "set") => {
                ("bytes_put", vec![U32, self.byte_item_type()], ty.clone())
            }
            (Bytes | BytesN(_), "push_back") => ("bytes_push", vec![self.byte_item_type()], Bytes),
            (Bytes | BytesN(_), "append") => ("bytes_append", vec![Bytes], Bytes),
            (Bytes | BytesN(_), "slice") => ("bytes_slice", vec![U32, U32], Bytes),
            (Bytes | BytesN(_), "front_unchecked") => ("bytes_front", vec![], U32),
            (Bytes | BytesN(_), "back_unchecked") => ("bytes_back", vec![], U32),
            (Bytes | BytesN(_), "pop_back") => ("bytes_pop", vec![], Bytes),
            (Bytes | BytesN(_), "insert") => {
                ("bytes_insert", vec![U32, self.byte_item_type()], Bytes)
            }
            (Bytes | BytesN(_), "remove") => ("bytes_del", vec![U32], Bytes),
            (Vec(_), "to_shuffled") => ("prng_vec_shuffle", vec![], ty.clone()),
            (Vec(_), "len") => ("vec_len", vec![], U32),
            (Vec(t), "get_unchecked") => ("vec_get", vec![U32], *t.clone()),
            (Vec(t), "set") => ("vec_put", vec![U32, *t.clone()], ty.clone()),
            (Vec(t), "push_back") => ("vec_push_back", vec![*t.clone()], ty.clone()),
            (Vec(t), "push_front") => ("vec_push_front", vec![*t.clone()], ty.clone()),
            (Vec(t), "front_unchecked") => ("vec_front", vec![], *t.clone()),
            (Vec(t), "back_unchecked") => ("vec_back", vec![], *t.clone()),
            (Vec(_), "pop_back") => ("vec_pop_back", vec![], ty.clone()),
            (Vec(_), "pop_front") => ("vec_pop_front", vec![], ty.clone()),
            (Vec(_), "remove") => ("vec_del", vec![U32], ty.clone()),
            (Vec(t), "insert") => ("vec_insert", vec![U32, *t.clone()], ty.clone()),
            (Vec(_), "append") => ("vec_append", vec![ty.clone()], ty.clone()),
            (Vec(_), "slice") => ("vec_slice", vec![U32, U32], ty.clone()),
            (Map(..), "len") => ("map_len", vec![], U32),
            (Map(k, v), "set") => ("map_put", vec![*k.clone(), *v.clone()], ty.clone()),
            (Map(k, v), "get_unchecked") => ("map_get", vec![*k.clone()], *v.clone()),
            (Map(k, _), "contains_key" | "has") => ("map_has", vec![*k.clone()], Bool),
            (Map(k, _), "remove") => ("map_del", vec![*k.clone()], ty.clone()),
            (Map(k, _), "keys") => ("map_keys", vec![], Vec(k.clone())),
            (Map(_, v), "values") => ("map_values", vec![], Vec(v.clone())),
            (U256, "pow") => ("u256_pow", vec![U32], U256),
            (I256, "pow") => ("i256_pow", vec![U32], I256),
            (U256, "checked_pow") => ("u256_checked_pow", vec![U32], Option(Box::new(U256))),
            (I256, "checked_pow") => ("i256_checked_pow", vec![U32], Option(Box::new(I256))),
            (U256, "to_be_bytes") => ("u256_val_to_be_bytes", vec![], BytesN(32)),
            (I256, "to_be_bytes") => ("i256_val_to_be_bytes", vec![], BytesN(32)),
            (Timepoint, "to_unix")
            | (Duration, "to_seconds")
            | (Timepoint | Duration, "to_u64" | "as_secs")
                if args.is_empty() =>
            {
                return Ok(Expr::call(Op::Convert, vec![recv], U64))
            }
            (BytesN(32), "to_bytes") if args.is_empty() && self.is_digest(&recv) => {
                return Ok(Self::hash_bytes(recv))
            }
            (Address, "to_payload") if args.is_empty() => return Ok(self.address_payload(recv)),
            (AddressPayload, "to_address") => {
                count(id, args.len(), 1)?;
                self.require_env(args.first().copied())?;
                return Ok(address_payload::address(recv));
            }
            (BytesN(n), "to_array") if args.is_empty() => {
                let recv = if self.is_digest(&recv) {
                    Self::hash_bytes(recv)
                } else {
                    recv
                };
                return Ok(recv.array_view(Array(Box::new(U8), *n)));
            }
            // SDK alloc copies exactly the current bytes. Host byte objects
            // are persistent, so later vector writes leave the source intact.
            (Bytes, "to_alloc_vec") if args.is_empty() => {
                return Ok(recv.array_view(HeapVec(Box::new(U8))))
            }
            (Bytes | BytesN(_), "as_slice") if args.is_empty() => return Ok(recv),
            (Void, "into_val") if args.is_empty() && matches!(hint, Some(Vec(t)) if **t == Val) => {
                // The unit tuple is an empty argument list. Its producer may
                // still perform a write, check authorization or abort.
                let mut code = recv.code;
                code.push(Step::Drop);
                let result = Expr::call(Op::Pack(vec![]), vec![], Vec(Box::new(Val)));
                code.extend(result.code);
                return Ok(Expr {
                    ty: result.ty,
                    code,
                });
            }
            (Tuple(_), "into_val")
                if args.is_empty() && matches!(hint, Some(Vec(t)) if **t == Val) =>
            {
                let recv = self.tuple_wire(recv)?;
                return Ok(Expr::call(
                    Op::Representation,
                    vec![recv],
                    Vec(Box::new(Val)),
                ));
            }

            (BytesN(_), "to_bytes" | "into_bytes" | "as_bytes" | "as_ref" | "borrow")
                if args.is_empty() =>
            {
                return recv.expect(&Bytes)
            }
            (U256 | I256 | Timepoint | Duration, "to_val_type")
            | (Symbol, "to_symbol_val")
            | (_, "as_val" | "to_val" | "into_val")
                if args.is_empty() =>
            {
                if let Some(wire) = self.defs.guest_collection(&recv.ty) {
                    return recv.array_view(wire).expect(&Val);
                }
                return self.wire_value(recv)?.expect(&Val);
            }
            (Val, "shallow_eq") => {
                count(id, args.len(), 1)?;
                let other = self.expr(args[0], Some(&Val))?;
                return Ok(Expr::call(
                    Op::Wire(Wire::ShallowEq),
                    vec![recv, other],
                    Bool,
                ));
            }
            (Val, "get_payload" | "get_tag" | "is_object" | "is_good") => {
                count(id, args.len(), 0)?;
                let (op, ret) = match id {
                    "get_payload" => (Wire::Payload, U64),
                    "get_tag" => (Wire::Tag, U32),
                    "is_object" => (Wire::Object, Bool),
                    _ => (Wire::Good, Bool),
                };
                return Ok(Expr::call(Op::Wire(op), vec![recv], ret));
            }
            (Val, "is_void" | "is_true" | "is_false") if args.is_empty() => {
                let literal = (id != "is_void").then_some(id == "is_true");
                return Ok(Expr::call(Op::IsVal(literal), vec![recv], Bool));
            }
            (Val, "as_type") if args.is_empty() => {
                return Ok(Expr::call(
                    Op::Convert,
                    vec![recv],
                    hint.ok_or("provide a type annotation")?.clone(),
                ))
            }
            _ => return Err(format!("unknown method {id} on {ty:?}")),
        };
        let mut inputs = vec![recv];
        if matches!(ty, Vec(_) | Map(..)) {
            inputs.extend(self.collection_args(id, &args, &params)?);
        } else {
            inputs.extend(self.many(id, &args, &params)?);
        }
        if matches!(host, "bytes_put" | "bytes_push" | "bytes_insert") {
            // The SDK evaluates the entire last argument at byte width.
            // Only the completed value is widened to a host U32Val.
            let byte = inputs.pop().unwrap();
            inputs.push(byte.expect(&U32)?);
        }
        // A bad SDK index must still report the host object error even
        // when the receiver was constructed from a private array. The
        // compiler's checked reads of its own buffers use Op::Host.
        let result = if matches!(host, "vec_get" | "bytes_get") {
            Expr::call(Op::ExplicitHost(host.into()), inputs, ret)
        } else {
            host_expr(host, inputs, ret)
        };
        if matches!(host, "bytes_get" | "bytes_front" | "bytes_back") {
            Ok(self.byte_item(result))
        } else {
            Ok(result)
        }
    }
}
