//! Match the SDK's distinct TTL modes, including its argument order.
use super::*;
use calls::host_expr;
use quote::ToTokens;
use sdk::Handle;
use soroban_env_common::ContractTtlExtension;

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

    // The SDK's executable descriptor is a local API type. Lower its
    // variants directly to the two host calls, without inventing a wire ABI.
    fn executable(&mut self, input: Option<&E>, code: &mut Code) -> Res<Vec<Expr>> {
        let Some(E::Call(executable)) = input else {
            return Err(
                "supply a ContractExecutable::Wasm or ContractExecutable::ExternalRef".into(),
            );
        };
        let name = path(&executable.func)?;
        count(&name, executable.args.len(), 1)?;
        let value = &executable.args[0];
        match name.as_str() {
            "ContractExecutable::Wasm" => {
                let hash = self
                    .expr(value, Some(&Ty::BytesN(32)))?
                    .expect(&Ty::Bytes)?;
                Ok(vec![hash])
            }
            "ContractExecutable::ExternalRef" => {
                let E::Struct(reference) = value else {
                    return Err("provide ContractExecutableRef { owner, tag }".into());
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
                let tag = Expr::call(Op::Host("create_executable_tag".into()), vec![tag], Ty::Val);
                Ok(vec![owner, tag])
            }
            _ => Err(format!("unknown executable variant {name}")),
        }
    }

    pub(super) fn replace_executable(&mut self, args: Args) -> Res<Expr> {
        if args.len() > 1 {
            return Err("update_current_contract expects one executable".into());
        }
        let mut code = vec![];
        let inputs = self.executable(args.first().copied(), &mut code)?;
        let host = if inputs.len() == 1 {
            "update_current_contract_wasm"
        } else {
            "update_current_contract_executable_ref"
        };
        code.extend(host_expr(host, inputs, Ty::Void).code);
        Ok(Expr { ty: Ty::Void, code })
    }

    pub(super) fn deployer(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Handle>> {
        let name = m.method.to_string();
        let args = m.args.iter().collect::<Args>();
        match name.as_str() {
            "with_address" | "with_current_contract" => {
                let base = if name == "with_address" {
                    count(&name, args.len(), 2)?;
                    self.expr(args[0], Some(&Ty::Address))?
                } else {
                    count(&name, args.len(), 1)?;
                    host_expr("get_current_contract_address", vec![], Ty::Address)
                };
                let salt = self.expr(args.last().unwrap(), Some(&Ty::BytesN(32)))?;
                Ok(Some(Handle::Deploy(base, Some(salt))))
            }
            "with_stellar_asset" => {
                count(&name, args.len(), 1)?;
                Ok(Some(Handle::Deploy(
                    self.expr(args[0], Some(&Ty::Bytes))?,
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
        id: &str,
        args: Args,
    ) -> Res<Expr> {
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
            (Some(salt), "deploy_contract") => {
                count(id, args.len(), 2)?;
                // SDK order is deployer, executable, constructor. The host
                // takes the salt after the executable. Save both first.
                let mut code = vec![];
                let mut inputs = vec![self.save(base, &mut code)];
                let salt = self.save(salt, &mut code);
                let executable = self.executable(Some(args[0]), &mut code)?;
                let host = if executable.len() == 1 {
                    "create_contract_with_constructor"
                } else {
                    "create_external_ref_contract"
                };
                inputs.extend(executable);
                inputs.push(salt);
                let params = Ty::Vec(Box::new(Ty::Val));
                let ctor = match args[1] {
                    E::Tuple(t) => {
                        self.collection("vec", t.elems.iter().collect(), Some(&params))?
                    }
                    e => self.expr(e, Some(&params))?,
                };
                inputs.push(ctor);
                code.extend(host_expr(host, inputs, Ty::Address).code);
                Ok(Expr {
                    ty: Ty::Address,
                    code,
                })
            }
            _ => Err(format!("unsupported deployment operation {id}")),
        }
    }
}
