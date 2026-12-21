//! SDK random operations consume the current call's Soroban PRNG.
//! Never substitute a guest-side random stream or turn a fill into a no-op.
use super::*;
use calls::host_expr;

fn sample(lo: Expr, hi: Expr) -> Expr {
    host_expr("prng_u64_in_inclusive_range", vec![lo, hi], Ty::U64)
}

fn generate(ty: Ty, previous: Option<Expr>) -> Res<Expr> {
    let length = match (&ty, previous) {
        (Ty::U64, _) => {
            return Ok(sample(
                Expr::literal(Ty::U64, 0),
                Expr::literal(Ty::U64, u64::MAX),
            ))
        }
        (Ty::BytesN(n), _) => Expr::literal(Ty::U32, n),
        (Ty::Bytes, Some(previous)) => host_expr("bytes_len", vec![previous], Ty::U32),
        _ => return Err("use u64 or BytesN for gen, or gen_len for variable bytes".into()),
    };
    Ok(host_expr("prng_bytes_new", vec![length], ty))
}

impl Scope<'_> {
    pub(super) fn random(&mut self, m: &syn::ExprMethodCall, hint: Option<&Ty>) -> Res<Expr> {
        let name = m.method.to_string();
        let id = name.as_str();
        let ty = if let Some(generic) = &m.turbofish {
            let Some(syn::GenericArgument::Type(t)) = generic.args.first() else {
                return Err("provide one output type for the PRNG".into());
            };
            count(id, generic.args.len(), 1)?;
            Some(self.defs.names.parse(t)?)
        } else {
            None
        };
        match id {
            "gen" => {
                count(id, m.args.len(), 0)?;
                generate(ty.or_else(|| hint.cloned()).unwrap_or(Ty::U64), None)
            }
            "gen_len" if ty.is_none() || ty == Some(Ty::Bytes) => {
                count(id, m.args.len(), 1)?;
                let n = self.expr(&m.args[0], Some(&Ty::U32))?;
                Ok(host_expr("prng_bytes_new", vec![n], Ty::Bytes))
            }
            "gen_range" if ty.is_none() || ty == Some(Ty::U64) => {
                count(id, m.args.len(), 1)?;
                let E::Range(r) = &m.args[0] else {
                    return Err("gen_range expects a u64 range".into());
                };
                let lo = match &r.start {
                    Some(n) => self.expr(n, Some(&Ty::U64))?,
                    None => Expr::literal(Ty::U64, 0),
                };
                let hi = match &r.end {
                    Some(n) => {
                        let bound = self.expr(n, Some(&Ty::U64))?;
                        if matches!(r.limits, syn::RangeLimits::HalfOpen(_)) {
                            self.arithmetic("-", bound, Expr::literal(Ty::U64, 1))?
                        } else {
                            bound
                        }
                    }
                    None => Expr::literal(Ty::U64, u64::MAX),
                };
                Ok(sample(lo, hi))
            }
            "fill" | "shuffle" if !self.spec => {
                count(id, m.args.len(), 1)?;
                let E::Reference(syn::ExprReference {
                    mutability: Some(_),
                    expr,
                    ..
                }) = &m.args[0]
                else {
                    return Err(format!("{id} expects &mut local"));
                };
                let key = path(expr)?;
                let Some(&(index, true)) = self.names.get(&key) else {
                    return Err(format!("use let mut {key} with {id}"));
                };
                let local = self.locals[index as usize].clone();
                if ty.is_some_and(|t| t != local) {
                    return Err(format!("type argument for {id} does not match {key}"));
                }
                let v = Expr::one(local.clone(), Step::Get(index));
                let mut code = if id == "shuffle" {
                    self.method(v, "to_shuffled", vec![], None)?
                } else {
                    generate(local, Some(v))?
                }
                .code;
                code.push(Step::Set(index));
                code.extend(Expr::void().code);
                Ok(Expr { ty: Ty::Void, code })
            }
            _ => Err(format!("unsupported PRNG method or type for {id}")),
        }
    }
}
