//! SDK Val constructors and inspection of statically shaped XDR values.
use super::*;
use stellar_xdr::ScValType;

impl Scope<'_> {
    // The SDK's const fns return the unprocessed XDR with crate paths.
    // Qualifiers matter. A contract can also declare its own Context.
    pub(super) fn sdk_spec(&self, owner: &str, method: &str) -> Option<&'static [u8]> {
        const SPECS: &[(&str, &[u8])] = include!("../stdlib/sdk-specs.in");
        let (module, name) = owner.rsplit_once("::").unwrap_or(("", owner));
        let token = matches!(name, "TokenFnSpec" | "StellarAssetFnSpec");
        let root = matches!(
            name,
            "ContractExecutable" | "ContractExecutableRef" | "Executable"
        );
        let auth = !token && name != "Executable";
        match module {
            "" if !self.defs.types.contains_key(name)
                || (auth && self.defs.origins.sdk_type(name)) => {}
            "soroban_sdk" if root => {}
            "token" | "soroban_sdk::token" if token => {}
            "auth" | "soroban_sdk::auth" if auth => {}
            _ => return None,
        }
        let local = format!("{name}::{method}");
        let index = SPECS
            .binary_search_by_key(&local.as_str(), |(key, _)| *key)
            .ok()?;
        Some(SPECS[index].1)
    }

    pub(super) fn val_constant(&self, id: &str) -> Res<Expr> {
        let value = match id {
            "FALSE" => Expr::literal(Ty::Bool, 0),
            "TRUE" => Expr::literal(Ty::Bool, 1),
            "VOID" => Expr::void(),
            "I32_ZERO" => Expr::literal(Ty::I32, 0),
            "I32_MIN" => Expr::literal(Ty::I32, i32::MIN),
            "I32_MAX" => Expr::literal(Ty::I32, i32::MAX),
            "U32_ZERO" | "U32_MIN" => Expr::literal(Ty::U32, 0),
            "U32_ONE" => Expr::literal(Ty::U32, 1),
            "U32_MAX" => Expr::literal(Ty::U32, u32::MAX),
            _ => return Err(format!("unknown Val constant {id}")),
        };
        value.expect(&Ty::Val)
    }

    pub(super) fn val_constructor(&mut self, method: &str, args: &[&E]) -> Res<Expr> {
        count(method, args.len(), usize::from(method != "from_void"))?;
        let value = match method {
            "from_void" => Expr::void(),
            "from_bool" => self.expr(args[0], Some(&Ty::Bool))?,
            "from_i32" => self.expr(args[0], Some(&Ty::I32))?,
            "from_u32" => self.expr(args[0], Some(&Ty::U32))?,
            "from_payload" => {
                let bits = self.expr(args[0], Some(&Ty::U64))?;
                return Ok(Expr::call(Op::Wire(Wire::FromPayload), vec![bits], Ty::Val));
            }
            "can_represent_scval_type" => {
                let id = path(args[0])?;
                let tag = ScValType::VARIANTS
                    .into_iter()
                    .find(|t| id.strip_prefix("ScValType::") == Some(t.name()))
                    .ok_or("expected a ScValType variant")?;
                let ok = soroban_env_common::Val::can_represent_scval_type(tag);
                return Ok(Expr::literal(Ty::Bool, u8::from(ok)));
            }
            "can_represent_scval" | "can_represent_scval_recursive" => {
                let mut code = vec![];
                let (tag, valid) = self.scval(args[0], &mut code)?;
                let ok = valid && soroban_env_common::Val::can_represent_scval_type(tag);
                code.extend(Expr::literal(Ty::Bool, u8::from(ok)).code);
                return Ok(Expr { ty: Ty::Bool, code });
            }
            _ => return Err(format!("unknown Val constructor {method}")),
        };
        value.expect(&Ty::Val)
    }
}
