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
                if matches!(ty, Ty::Val | Ty::Vec(_) | Ty::Map(..)) {
                    None
                } else {
                    Some(&ty)
                },
            )?;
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
            let value = host_expr(id, values, ty);
            return Ok(if downcast {
                Expr::call(Op::Convert, vec![value], ret)
            } else {
                value
            });
        }
        Ok(host_expr(id, values, ret))
    }

    fn error(&self, e: &E) -> Res<Op> {
        if let Ok(v) = unsigned(e) {
            return Ok(Op::Guard(v, None));
        }
        let name = path(e)?;
        if let Some((ty, case)) = name.split_once("::") {
            if let Some(Data::Enum(codes, true)) = self.defs.types.get(ty) {
                if let Some(&n) = codes.get(case) {
                    return Ok(Op::Guard(n, Some(ty.to_owned())));
                }
            }
        }
        Err(format!("expected a contract error code, got {name}"))
    }

    pub(super) fn mac(&mut self, m: &syn::Macro, hint: Option<&Ty>) -> Res<Expr> {
        let name = m.path.get_ident().ok_or("unknown macro")?.to_string();
        if name == "matches" {
            return self.matches(m);
        }
        let inputs = m
            .parse_body_with(Punctuated::<E, Token![,]>::parse_terminated)
            .map_err(|e| e.to_string())?;
        let mut args = inputs.iter().collect::<Args>();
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
            "debug_assert" | "debug_assert_eq" | "debug_assert_ne" | "log" => {
                self.debug_only(&name, &args)
            }
            "assert_eq" | "assert_ne" => self.compare_assertion(&name, &args),
            "panic"
                if args.is_empty()
                    || matches!(
                        args.as_slice(),
                        [E::Lit(syn::ExprLit {
                            lit: syn::Lit::Str(_),
                            ..
                        })]
                    ) =>
            {
                Ok(Expr::call(
                    Op::Assert,
                    vec![Expr::literal(Ty::Bool, 0)],
                    hint.cloned().unwrap_or(Ty::Void),
                ))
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
                    Op::Guard(1, None)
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

    fn fail(&self, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        Ok(Expr::call(
            self.error(e)?,
            vec![Expr::literal(Ty::Bool, 0)],
            hint.cloned().unwrap_or(Ty::Void),
        ))
    }

    pub(super) fn call(&mut self, id: &str, mut args: Args, hint: Option<&Ty>) -> Res<Expr> {
        let id = match id.split_once("::") {
            Some((ns, method))
                if ((ns == "Self" && self.associated)
                    || self.defs.contract.as_deref() == Some(ns))
                    && self.defs.associated.contains(method) =>
            {
                method
            }
            _ => id,
        };
        if let Some(sig) = self.defs.functions.get(id) {
            if id == "__constructor" || id == "__check_auth" {
                return Err(format!("cannot call reserved entry {id}"));
            }
            if self.defs.environments.contains_key(id) {
                self.require_env(args.first().copied())?;
                args.remove(0);
            }
            let values = self.many(id, &args, &argument_types(sig))?;
            let mut code: Code = values.into_iter().flat_map(|v| v.code).collect();
            code.push(Step::Invoke(id.to_owned()));
            return Ok(Expr {
                ty: sig.ret.clone(),
                code,
            });
        }
        if let Some((ns, method)) = id.split_once("::") {
            if let Some(kind) = Wrapper::parse(ns) {
                return self.wrapper(kind, method, args);
            }
        }
        if let Some((kind @ ("TokenArgs" | "StellarAssetArgs"), method)) = id
            .strip_prefix("soroban_sdk::token::")
            .or_else(|| id.strip_prefix("token::"))
            .unwrap_or(id)
            .split_once("::")
        {
            let (types, _) = token(method, kind)?;
            let values = self.many(id, &args, &types)?;
            return Ok(if types.is_empty() {
                Expr::void()
            } else {
                Expr::call(Op::Pack(vec![]), values, Ty::Tuple(types))
            });
        }
        if let Some(name) = id.strip_suffix("::default") {
            count(id, args.len(), 0)?;
            let ty = Ty::simple(name).unwrap_or_else(|| Ty::Named(name.into()));
            return self.defs.default_value(&ty);
        }
        if id == "old" && self.spec && args.len() == 1 {
            let v = self.expr(args[0], hint)?;
            return Ok(Expr::one(v.ty, Step::Old(v.code)));
        }
        if id == "response" && self.spec && args.len() == 1 {
            let index = unsigned(args[0])? as usize;
            let t = self
                .responses
                .get(index)
                .ok_or("response needs an earlier calls clause")?;
            return Ok(Expr::one(t.clone(), Step::Response(index)));
        }
        if matches!(
            id,
            "Vec::from_array"
                | "Vec::from_slice"
                | "Vec::from_iter"
                | "Map::from_array"
                | "Bytes::from_array"
                | "Bytes::from_slice"
                | "BytesN::from_array"
        ) {
            count(id, args.len(), 2)?;
            self.require_env(Some(args[0]))?;
            let kind = match id.split_once("::").unwrap().0 {
                "Vec" => "vec",
                "Map" => "map",
                "Bytes" => "bytes",
                _ => "bytesn",
            };
            return self.array_literal(kind, args[1], hint);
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
                | "String::from_bytes"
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
            ("Some", [e], _) => {
                let inner = if let Some(Ty::Option(t)) = hint {
                    Some(&**t)
                } else {
                    None
                };
                let v = self.expr(e, inner)?;
                let ty = Ty::Option(Box::new(v.ty.clone()));
                ty.valid(self.defs)?;
                return Ok(Expr::call(Op::Wrap, vec![v], ty));
            }
            ("Ok", [e], Some(t @ Ty::Result(ok, _))) => {
                let v = self.expr(e, Some(ok))?;
                return Ok(Expr::call(Op::Wrap, vec![v], t.clone()));
            }
            ("Err", [e], Some(t @ Ty::Result(_, err))) => {
                let error = self.expr(e, Some(err))?;
                return Ok(Expr::call(Op::Failure, vec![error], t.clone()));
            }
            ("Vec::new", [], Some(t @ Ty::Vec(_))) => {
                return Ok(host_expr("vec_new", vec![], t.clone()))
            }
            ("Map::new", [], Some(t @ Ty::Map(..))) => {
                return Ok(host_expr("map_new", vec![], t.clone()))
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
            ("String::from_bytes", [e], _) => {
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
            ("Symbol::new", [e], _) => return self.expr(e, Some(&Ty::Symbol)),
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
            let types = fields.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>();
            return Ok(Expr::call(
                Op::Pack(vec![]),
                self.many(id, &args, &types)?,
                Ty::Named(id.into()),
            ));
        }
        if let Some(Data::Union(cases)) = self.defs.types.get(ns) {
            let fields = cases
                .get(method)
                .ok_or_else(|| format!("unknown variant {id}"))?;
            return Ok(Expr::call(
                Op::Variant(method.into()),
                self.many(id, &args, fields)?,
                Ty::Named(ns.into()),
            ));
        }
        if ns == "env" && matches!(method, "invoke_contract" | "try_invoke_contract") {
            let params = [Ty::Address, Ty::Symbol, Ty::Vec(Box::new(Ty::Val))];
            let values = self.many(id, &args, &params)?;
            let fallible = method.starts_with("try_");
            let ret = if fallible {
                Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error))
            } else {
                hint.cloned().unwrap_or(Ty::Val)
            };
            return Ok(Expr::call(
                Op::External(Invocation {
                    method: None,
                    fallible,
                    output: ret.clone(),
                }),
                values,
                ret,
            ));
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
        if ns == "token"
            || self
                .defs
                .clients
                .keys()
                .any(|k| k.starts_with(&format!("{ns}::")))
        {
            return self.client_method(ns, method, args, None);
        }
        if let Some(t) = Ty::simple(ns).filter(|t| t.integer().is_some()) {
            if matches!(
                method,
                "from"
                    | "from_u32"
                    | "from_i32"
                    | "from_u64"
                    | "from_i64"
                    | "from_i128"
                    | "from_u128"
            ) && args.len() == 1
            {
                let src = self.expr(
                    args[0],
                    Ty::simple(method.trim_start_matches("from_")).as_ref(),
                )?;
                if src.ty.integer().is_some() {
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
            }
        }
        Err(format!("unknown function {id}"))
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
            let values = if let Some(target) = target {
                let mut values = vec![target];
                values.extend(self.many(&id, &args, &types)?);
                values
            } else {
                types.insert(0, Ty::Address);
                self.many(&id, &args, &types)?
            };
            // SDK clients unwrap a declared Result<T, E> on a normal call.
            // The Rattle static shorthand keeps its original wire-level type.
            let (value, error) = match ret {
                Ty::Result(ok, err) if generated || fallible => (*ok, *err),
                ty => (ty, Ty::Error),
            };
            let ret = match (generated, fallible) {
                (true, true) => Ty::Result(Box::new(Ty::Val), Box::new(Ty::Error)),
                (false, true) => Ty::Result(Box::new(value.clone()), Box::new(Ty::Error)),
                (_, false) => value.clone(),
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
            return if generated && fallible && !self.spec {
                self.attempted(call, value, error)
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
        let id = match id {
            "unwrap_optimized" => "unwrap",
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
        if id == "clone" && args.is_empty() {
            return Ok(recv);
        }
        if let Curve(kind) = ty {
            return self.wrapper_method(kind, recv, id, args);
        }
        if let LocalResult(ok, err) = &ty {
            return self.local_method(recv, id, args, ok, err);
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
        if let (Vec(t), "binary_search", [key]) = (&ty, id, args.as_slice()) {
            let value = self.expr(key, Some(t))?;
            return self.search(recv, value);
        }
        if let (Result(_, error), "unwrap_err", []) = (&ty, id, args.as_slice()) {
            return Ok(Expr::call(Op::UnwrapError, vec![recv], *error.clone()));
        }
        if let (Option(t), "ok_or", [e]) = (&ty, id, args.as_slice()) {
            let error = self.expr(e, None)?;
            let ret = Result(t.clone(), Box::new(error.ty.clone()));
            ret.valid(self.defs)?;
            // ok_or evaluates its argument even when the option is present.
            let mut code = vec![];
            let value = self.save(recv, &mut code);
            let error = self.save(error, &mut code);
            let test = Expr::call(Op::IsSome, vec![value.clone()], Bool);
            let inner = Expr::call(Op::Unwrap, vec![value], *t.clone());
            let yes = Expr::call(Op::Wrap, vec![inner], ret.clone());
            let no = Expr::call(Op::Failure, vec![error], ret.clone());
            code.extend(expr::branch(test, yes, no)?.code);
            return Ok(Expr { ty: ret, code });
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
                    return Ok(Expr::call(
                        Op::Or,
                        vec![recv, self.defs.default_value(t)?],
                        *t.clone(),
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
            (Vec(_) | Bytes, "slice", [E::Range(range)]) => return self.slice(recv, range),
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
                    vec![recv, self.expr(e, Some(t))?],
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
                    _ => (U32, U32),
                };

                let mut inputs = vec![recv];
                let types = if id == "get" { vec![n] } else { vec![] };
                inputs.extend(self.many(id, &args, &types)?);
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
            (Address, "executable") if self.defs.contract.is_some() => {
                ("get_address_executable", vec![], Option(Box::new(Val)))
            }
            (Address, "executable") => ("get_address_executable", vec![], Val),
            (MuxedAddress, "address") => ("get_address_from_muxed_address", vec![], Address),
            (MuxedAddress, "id") => ("get_id_from_muxed_address", vec![], Option(Box::new(U64))),
            (MuxedAddress, "to_strkey") => ("muxed_address_to_strkey", vec![], String),
            (String, "len") => ("string_len", vec![], U32),
            (String, "to_bytes") => ("string_to_bytes", vec![], Bytes),
            (Symbol, "len") => ("symbol_len", vec![], U32),
            (Bytes | BytesN(_), "to_string") => ("bytes_to_string", vec![], String),
            (Bytes | BytesN(_), "len") => ("bytes_len", vec![], U32),
            (Bytes | BytesN(_), "get_unchecked") => ("bytes_get", vec![U32], U32),
            (Bytes | BytesN(_), "set") => ("bytes_put", vec![U32, U32], ty.clone()),
            (Bytes | BytesN(_), "push_back") => ("bytes_push", vec![U32], Bytes),
            (Bytes | BytesN(_), "append") => ("bytes_append", vec![Bytes], Bytes),
            (Bytes | BytesN(_), "slice") => ("bytes_slice", vec![U32, U32], Bytes),
            (Bytes | BytesN(_), "front_unchecked") => ("bytes_front", vec![], U32),
            (Bytes | BytesN(_), "back_unchecked") => ("bytes_back", vec![], U32),
            (Bytes | BytesN(_), "pop_back") => ("bytes_pop", vec![], Bytes),
            (Bytes | BytesN(_), "insert") => ("bytes_insert", vec![U32, U32], Bytes),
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
                return Ok(recv)
            }
            (BytesN(_), "to_array") | (Bytes | BytesN(_), "as_slice") if args.is_empty() => {
                return Ok(recv)
            }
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
                // The tuple already holds the SDK's argument vector. Keep
                // the same handle and evaluate the receiver exactly once.
                ty.wire_safe()?;
                return Ok(Expr::call(
                    Op::Representation,
                    vec![recv],
                    Vec(Box::new(Val)),
                ));
            }

            (BytesN(_), "into") if args.is_empty() && hint == Some(&Bytes) => {
                return recv.expect(&Bytes)
            }
            (BytesN(_), "to_bytes" | "into_bytes" | "as_bytes") if args.is_empty() => {
                return recv.expect(&Bytes)
            }
            (U256 | I256 | Timepoint | Duration, "to_val_type")
            | (Symbol, "to_symbol_val")
            | (_, "as_val" | "to_val" | "into_val")
                if args.is_empty() =>
            {
                return recv.expect(&Val)
            }
            (_, "to_xdr") => {
                ty.wire_safe()?;
                ("serialize_to_bytes", vec![], Bytes)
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
        inputs.extend(self.many(id, &args, &params)?);
        Ok(host_expr(host, inputs, ret))
    }
}
