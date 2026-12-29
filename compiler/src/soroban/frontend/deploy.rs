//! Match the SDK's distinct TTL modes, including its argument order.
use super::*;
use calls::host_expr;
use quote::ToTokens;
use sdk::Handle;
use soroban_env_common::ContractTtlExtension;

enum Executable {
    Wasm(Expr),
    External(Expr, Expr),
    Value(Expr),
}

struct Creation {
    base: Expr,
    salt: Expr,
    args: Expr,
}

const EXECUTABLE: &str = "supply a ContractExecutable::Wasm or ContractExecutable::ExternalRef";

impl Scope<'_> {
    pub(super) fn extend_contract(&mut self, method: &str, args: Args) -> Res<Expr> {
        let plain = method.strip_suffix("_with_limits");
        let (id, mode) = match plain.unwrap_or(method) {
            "extend_ttl" => (
                "extend_contract_instance_and_code_ttl",
                ContractTtlExtension::InstanceAndCode,
            ),
            "extend_ttl_for_contract_instance" => (
                "extend_contract_instance_ttl",
                ContractTtlExtension::Instance,
            ),
            "extend_ttl_for_code" => ("extend_contract_code_ttl", ContractTtlExtension::Code),
            _ => return Err(format!("unsupported deployer method {method}")),
        };
        if plain.is_some() {
            let mut values = self.many(method, &args, &[Ty::Address, Ty::U32, Ty::U32, Ty::U32])?;
            values.insert(1, Expr::literal(Ty::U32, mode as u32));
            Ok(host_expr(
                "extend_contract_instance_and_code_ttl_v2",
                values,
                Ty::Void,
            ))
        } else {
            let values = self.many(method, &args, &[Ty::Address, Ty::U32, Ty::U32])?;
            Ok(host_expr(id, values, Ty::Void))
        }
    }

    // A Rust byte string has type &[u8; N], and a string literal is
    // already &str. Count any explicit reference outside that implicit
    // borrow. Named references keep the depth recorded by their binding.
    pub(super) fn byte_source_depth(&self, input: &E) -> usize {
        let plain = borrows::strip(input);
        if let E::Reference(r) = plain {
            return 1 + self.byte_source_depth(&r.expr);
        }
        self.reference_depth(plain).max(usize::from(
            self.byte_string_width(plain).is_some() || self.static_message(plain),
        ))
    }

    // Unlike the generic deploy and deploy_v2 inputs, this enum field
    // requires an owned BytesN<32>. Supply a hint to explicit conversions
    // but inspect the operand before implicit array/byte coercions.
    pub(super) fn executable_hash(&mut self, input: &E) -> Res<Expr> {
        let raw = self.expression(borrows::strip(input), Some(&Ty::BytesN(32)))?;
        if raw.ty != Ty::BytesN(32) {
            return Err(format!(
                "ContractExecutable::Wasm expected BytesN(32), got {:?}",
                raw.ty
            ));
        }
        if self.is_digest(&raw) || self.byte_source_depth(input) != 0 {
            return Err("ContractExecutable::Wasm requires an owned BytesN<32>. Convert the source explicitly".into());
        }
        Ok(raw)
    }

    // Preserve the short path for literal descriptors. A bound or returned
    // descriptor is a normal, checked SDK union. Evaluate it just once.
    fn executable(&mut self, input: &E, code: &mut Code) -> Res<Executable> {
        let call = if let E::Call(c) = input {
            Some((path(&c.func)?, c))
        } else {
            None
        };
        let Some((name, executable)) = call.filter(|(name, _)| {
            name.starts_with("ContractExecutable::") || name.starts_with("Executable::")
        }) else {
            let value = self.expr(input, None)?;
            if value.ty != Ty::Named("ContractExecutable".into()) {
                return Err(EXECUTABLE.into());
            }
            return Ok(Executable::Value(self.save(value, code)));
        };
        count(&name, executable.args.len(), 1)?;
        let value = &executable.args[0];
        match name.as_str() {
            "ContractExecutable::Wasm" => {
                let hash = self.executable_hash(value)?.expect(&Ty::Bytes)?;
                Ok(Executable::Wasm(hash))
            }
            "ContractExecutable::ExternalRef" => {
                let E::Struct(reference) = value else {
                    let reference = self.expr(value, None)?;
                    if reference.ty != Ty::Named("ContractExecutableRef".into()) {
                        return Err("provide ContractExecutableRef { owner, tag }".into());
                    }
                    let saved = self.save(reference, code);
                    let (owner, tag) = self.reference_fields(saved)?;
                    return Ok(self.external_reference(owner, tag, code));
                };
                if !reference.path.is_ident("ContractExecutableRef")
                    || reference.fields.len() != 2
                    || reference.rest.is_some()
                {
                    return Err("provide ContractExecutableRef { owner, tag }".into());
                }
                let first = &reference.fields[0];
                let second = &reference.fields[1];
                let (owner, tag) = match (
                    first.member.to_token_stream().to_string().as_str(),
                    second.member.to_token_stream().to_string().as_str(),
                ) {
                    ("owner", "tag") => (
                        self.expr(&first.expr, Some(&Ty::Address))?,
                        self.expr(&second.expr, Some(&Ty::String))?,
                    ),
                    ("tag", "owner") => {
                        let tag = self.expr(&first.expr, Some(&Ty::String))?;
                        let tag = self.save(tag, code);
                        (self.expr(&second.expr, Some(&Ty::Address))?, tag)
                    }
                    _ => return Err("executable references need one owner and one tag".into()),
                };
                Ok(self.external_reference(owner, tag, code))
            }
            _ => Err(format!("unknown executable variant {name}")),
        }
    }

    // Finish evaluating the descriptor before the constructor operands.
    // The host tag is created later, inside the SDK call.
    fn external_reference(&mut self, owner: Expr, tag: Expr, code: &mut Code) -> Executable {
        Executable::External(self.save(owner, code), self.save(tag, code))
    }

    fn reference_fields(&self, reference: Expr) -> Res<(Expr, Expr)> {
        Ok((
            self.project(reference.clone(), "owner".into())?,
            self.project(reference, "tag".into())?,
        ))
    }

    // A failing argument expression precedes tag creation. Conversely a
    // failing tag must not invoke a guest ConstructorArgs encoder.
    fn dispatch_executable(
        &mut self,
        executable: Executable,
        creation: Option<Creation>,
        code: Code,
    ) -> Res<Expr> {
        let wasm = |hash| match &creation {
            Some(c) => host_expr(
                "create_contract_with_constructor",
                vec![c.base.clone(), hash, c.salt.clone(), c.args.clone()],
                Ty::Address,
            ),
            None => host_expr("update_current_contract_wasm", vec![hash], Ty::Void),
        };
        let external = |owner, tag, creation: Option<Creation>| {
            let tag = host_expr("create_executable_tag", vec![tag], Ty::Val);
            match creation {
                Some(c) => host_expr(
                    "create_external_ref_contract",
                    vec![c.base, owner, tag, c.salt, c.args],
                    Ty::Address,
                ),
                None => host_expr(
                    "update_current_contract_executable_ref",
                    vec![owner, tag],
                    Ty::Void,
                ),
            }
        };
        let value = match executable {
            Executable::Wasm(hash) => wasm(hash),
            Executable::External(owner, tag) => external(owner, tag, creation),
            Executable::Value(value) => {
                let tag = Expr::call(Op::Field("0".into()), vec![value.clone()], Ty::Symbol);
                let symbol = Expr::call(Op::Data(b"Wasm".to_vec()), vec![], Ty::Symbol);
                let test = self.arithmetic("==", tag, symbol)?;
                let hash = Expr::call(Op::Field("1".into()), vec![value.clone()], Ty::BytesN(32));
                let reference = Expr::call(
                    Op::Field("1".into()),
                    vec![value],
                    Ty::Named("ContractExecutableRef".into()),
                );
                let yes = wasm(hash.expect(&Ty::Bytes)?);
                let mut branch = vec![];
                let reference = self.save(reference, &mut branch);
                let (owner, tag) = self.reference_fields(reference)?;
                let no = pattern::append(branch, external(owner, tag, creation));
                expr::select(test, yes, no)
            }
        };
        Ok(pattern::append(code, value))
    }

    pub(super) fn replace_executable(&mut self, args: Args) -> Res<Expr> {
        if args.len() > 1 {
            return Err("update_current_contract expects one executable".into());
        }
        let mut code = vec![];
        let executable = self.executable(args.first().ok_or(EXECUTABLE)?, &mut code)?;
        self.dispatch_executable(executable, None, code)
    }

    fn constructor_args(
        &mut self,
        input: &E,
        declared: Option<&syn::Type>,
        capture: bool,
        operands: &mut Code,
    ) -> Res<Expr> {
        let params = Ty::Vec(Box::new(Ty::Val));
        if let E::Tuple(tuple) = borrows::strip(input) {
            if tuple.elems.len() > 13 {
                return Err("ConstructorArgs accepts tuples of at most 13 elements".into());
            }
            let fields = self.service_fields(tuple, declared)?;
            let words = self.service_words(fields, capture, operands)?;
            return Ok(Expr::call(Op::Pack(vec![]), words, params));
        }
        let value = self.service_argument(input, declared)?;
        if self.defs.uses_argument_marker(&value.ty, "ConstructorArgs") {
            let value = self.save(value, operands);
            return self.marked_arguments(value);
        }
        if !matches!(value.ty, Ty::Tuple(_) | Ty::Void | Ty::Vec(_)) {
            return Err("expected ConstructorArgs, use a tuple, () or an SDK Vec".into());
        }
        let value = if capture || value.ty.wire_safe().is_err() {
            self.save(value, operands)
        } else {
            value
        };
        self.convert_sdk(value, params, false)
    }

    // These SDK parameters take impl IntoVal, not the underlying host
    // BytesObject. Keep the source expression and conversion separate:
    // the SDK can run other code between evaluating and converting it.
    fn deployment_input(&mut self, method: &str, input: &E, target: &Ty) -> Res<Expr> {
        let plain = borrows::strip(input);
        let source = if matches!(plain, E::Array(_) | E::Repeat(_)) {
            // Infer u8 for unsuffixed elements without erasing the extent.
            self.expression(plain, Some(target))?
        } else if self.static_message(input) {
            self.borrowed_text(input)?
        } else {
            self.expr(input, None)?
        };
        // The SDK implements IntoVal for &[u8] and &str, not for a
        // reference to an owned array, Bytes, BytesN or private wrapper.
        if self.byte_source_depth(input)
            > usize::from(matches!(source.ty, Ty::Slice(..) | Ty::Text(_)))
        {
            return Err(format!(
                "{method} expects IntoVal<Env, {}> by value. Pass a byte slice as &[u8]",
                analysis::spelling(target)
            ));
        }
        if *target == Ty::Bytes && self.is_digest(&source) {
            return Err(format!(
                "{method} expects IntoVal<Env, Bytes>. Convert Hash<32> with .to_bytes() first"
            ));
        }
        if !self
            .defs
            .sdk_target_bound(&source.ty, "IntoVal", &generic::source_type(target))?
        {
            return Err(format!(
                "{method} expects IntoVal<Env, {}>, got {}",
                analysis::spelling(target),
                analysis::spelling(&source.ty)
            ));
        }
        Ok(source)
    }

    fn deployment_bytes(&mut self, method: &str, input: &E, target: Ty) -> Res<Expr> {
        let source = self.deployment_input(method, input, &target)?;
        self.sdk_trait_value("into_val", source, target)
    }

    pub(super) fn deployment_wasm(&mut self, method: &str, args: Args) -> Res<Expr> {
        count(method, args.len(), 1)?;
        if method == "upload_contract_wasm" {
            let wasm = self.deployment_bytes(method, args[0], Ty::Bytes)?;
            Ok(host_expr("upload_wasm", vec![wasm], Ty::BytesN(32)))
        } else {
            let hash = self.deployment_bytes(method, args[0], Ty::BytesN(32))?;
            Ok(host_expr(method, vec![hash.expect(&Ty::Bytes)?], Ty::Void))
        }
    }

    pub(super) fn deployer(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Handle>> {
        let name = m.method.to_string();
        let args = m.args.iter().collect::<Args>();
        match name.as_str() {
            "with_address" | "with_current_contract" => {
                let (base, salt) = if name == "with_address" {
                    count(&name, args.len(), 2)?;
                    let base = self.expr(args[0], Some(&Ty::Address))?;
                    (
                        base,
                        self.deployment_input(&name, args[1], &Ty::BytesN(32))?,
                    )
                } else {
                    count(&name, args.len(), 1)?;
                    // Evaluate the caller's expression, query the current
                    // address, then invoke the salt's IntoVal implementation.
                    let mut salt = self.deployment_input(&name, args[0], &Ty::BytesN(32))?;
                    let mut code = vec![];
                    if !matches!(salt.code.as_slice(), [Step::Get(_)]) {
                        salt = self.save(salt, &mut code);
                    }
                    let base = host_expr("get_current_contract_address", vec![], Ty::Address);
                    (pattern::append(code, base), salt)
                };
                let salt = self.sdk_trait_value("into_val", salt, Ty::BytesN(32))?;
                Ok(Some(Handle::Deploy(base, Some(salt))))
            }
            "with_stellar_asset" => {
                count(&name, args.len(), 1)?;
                Ok(Some(Handle::Deploy(
                    self.deployment_bytes(&name, args[0], Ty::Bytes)?,
                    None,
                )))
            }
            _ => Ok(None),
        }
    }

    pub(super) fn deploy_method(
        &mut self,
        base: Expr,
        salt: Option<Expr>,
        m: &syn::ExprMethodCall,
    ) -> Res<Expr> {
        let method = m.method.to_string();
        let id = method.as_str();
        let args = m.args.iter().collect::<Args>();
        if m.turbofish.is_some() && !matches!(id, "deploy_v2" | "deploy_contract") {
            return Err(format!("{id} takes no SDK type arguments"));
        }
        match (salt, id) {
            (None, "deployed_address" | "deploy") => {
                count(id, args.len(), 0)?;
                let host = if id == "deploy" {
                    "create_asset_contract"
                } else {
                    "get_asset_contract_id"
                };
                Ok(host_expr(host, vec![base], Ty::Address))
            }
            (Some(salt), "deployed_address") => {
                count(id, args.len(), 0)?;
                Ok(host_expr("get_contract_id", vec![base, salt], Ty::Address))
            }
            (Some(salt), "deploy_contract" | "deploy_v2" | "deploy") => {
                count(id, args.len(), if id == "deploy" { 1 } else { 2 })?;
                // SDK order is deployer, executable, constructor. The host
                // takes the salt after the executable. Save both first.
                let mut code = vec![];
                let base = self.save(base, &mut code);
                let salt = self.save(salt, &mut code);
                let mut defer_hash = false;
                let executable = if id == "deploy_contract" {
                    self.executable(args[0], &mut code)?
                } else {
                    // Both legacy methods take a hash directly. The original
                    // deploy uses the host operation without a constructor.
                    let mut source = self.deployment_input(id, args[0], &Ty::BytesN(32))?;
                    // deploy_v2 evaluates both arguments before it converts
                    // the hash. The hash conversion precedes ConstructorArgs.
                    // An already typed hash has an identity conversion.
                    if id == "deploy_v2" && source.ty != Ty::BytesN(32) {
                        defer_hash = true;
                        source = self.save(source, &mut code);
                    }
                    let hash = self
                        .sdk_trait_value("into_val", source, Ty::BytesN(32))?
                        .expect(&Ty::Bytes)?;
                    if id == "deploy" {
                        return Ok(pattern::append(
                            code,
                            host_expr("create_contract", vec![base, hash, salt], Ty::Address),
                        ));
                    }
                    Executable::Wasm(hash)
                };
                let [ty] = sdk::arguments::types(m)?;
                let mut operands = vec![];
                // In SDK 30.1 deploy_contract evaluates the Rust operands
                // first, creates the external tag, then encodes ConstructorArgs.
                // Even () and all-wire tuples allocate a vector at that point.
                let capture = defer_hash || !matches!(executable, Executable::Wasm(_));
                let encoded = self.constructor_args(args[1], ty, capture, &mut operands)?;
                let args = if capture {
                    code.extend(operands);
                    encoded
                } else {
                    // The hash expression is still on the host call path,
                    // before its constructor argument.
                    pattern::append(operands, encoded)
                };
                self.dispatch_executable(executable, Some(Creation { base, salt, args }), code)
            }
            _ => Err(format!("unsupported deployment operation {id}")),
        }
    }
}
