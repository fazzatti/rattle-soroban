//! SDK random operations consume the current call's Soroban PRNG.
//! Never substitute a guest-side random stream or turn a fill into a no-op.
mod custom;
use super::*;
use calls::host_expr;
pub(super) use custom::{Bounds, Endpoint};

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
        (Ty::Array(item, n), _) if **item == Ty::U8 => {
            let length = Expr::literal(Ty::U32, n);
            return Ok(host_expr("prng_bytes_new", vec![length], Ty::BytesN(*n)).array_view(ty));
        }
        (Ty::Slice(item, _), Some(view)) if **item == Ty::U8 => {
            let length = arrays::len(&view);
            return Ok(host_expr("prng_bytes_new", vec![length], Ty::Bytes).array_view(ty));
        }
        _ => {
            return Err(
                "use u64 or BytesN or [u8; N] for gen, or gen_len for variable bytes".into(),
            )
        }
    };
    Ok(host_expr("prng_bytes_new", vec![length], ty))
}

impl Scope<'_> {
    // Evaluate both bound expressions in source order before applying
    // the SDK's checked endpoint shifts. A failing shift never draws.
    fn draw_range(&mut self, arg: &E) -> Res<Expr> {
        if let Some(sdk::Handle::PrngRange(bounds)) = self.handle(arg) {
            if matches!(borrows::strip(arg), E::Reference(_)) {
                return Err("pass the GenRange argument by value".into());
            }
            let (lo, hi) = bounds.for_draw()?;
            return Ok(sample(lo, hi));
        }
        let mut code = vec![];
        let (lo, hi) = match borrows::strip(arg) {
            E::Range(r) => {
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
                (lo, hi)
            }
            E::Tuple(bounds) if bounds.elems.len() == 2 => {
                if let Some(pair) = self.projected_pair(bounds, &Ty::U64, &mut code)? {
                    let (lo, hi) = pair.for_draw()?;
                    return Ok(pattern::append(code, sample(lo, hi)));
                }
                let [lower, upper] = self.bound_pair(bounds, &Ty::U64, None)?;
                let mut save = |endpoint, fallback: u64| -> Res<(Expr, bool)> {
                    match endpoint {
                        Some((value, inc)) => {
                            let v = self.expr(value, Some(&Ty::U64))?;
                            Ok((self.save(v, &mut code), inc))
                        }
                        None => Ok((Expr::literal(Ty::U64, fallback), true)),
                    }
                };
                let (mut lo, lower) = save(lower, 0)?;
                let (mut hi, upper) = save(upper, u64::MAX)?;
                if !lower {
                    lo = self.arithmetic("+", lo, Expr::literal(Ty::U64, 1))?
                }
                if !upper {
                    hi = self.arithmetic("-", hi, Expr::literal(Ty::U64, 1))?
                }
                (lo, hi)
            }
            other => self.draw_bounds(other, &mut code)?,
        };
        Ok(pattern::append(code, sample(lo, hi)))
    }

    pub(super) fn random_type(&self, ty: &syn::Type) -> Res<Ty> {
        match ty {
            syn::Type::Slice(s) => Ok(Ty::Slice(Box::new(self.local_type(&s.elem)?), u32::MAX)),
            _ => self.local_type(ty),
        }
    }

    // Evaluate the destination and check its bounds before drawing. Save
    // the host result once even when a window needs both prefix and suffix.
    pub(super) fn random_fill(&mut self, arg: &E, explicit: Option<Ty>, prng: &E) -> Res<Expr> {
        if self.spec {
            return Err("fill belongs in the function body".into());
        }
        let arg = borrows::strip(arg);
        let (place, before) = if path(arg)
            .ok()
            .and_then(|name| self.names.get(&name))
            .is_some_and(|(slot, _)| self.aliases.contains_key(slot))
        {
            self.mutable_place(arg)?
        } else {
            self.access(arg)?
                .ok_or("fill expects &mut local or a mutable byte slice")?
        };
        if let Some(ty) = explicit {
            let slice = matches!((&ty, &before.ty),
                (Ty::Slice(a, _), Ty::Array(b, _) | Ty::Slice(b, _)) if a == b);
            if ty != before.ty && !slice {
                return Err(format!(
                    "type argument for fill does not match {:?}",
                    before.ty
                ));
            }
        }
        if before.ty.data_name().is_some() {
            return self.random_receiver("fill", Some(place), before, prng);
        }
        let mut code = vec![];
        let value = self.save(before, &mut code);
        let drawn = generate(value.ty.clone(), Some(value))?;
        let drawn = self.save(drawn, &mut code);
        place.store(self, drawn, &mut code);
        Ok(pattern::append(code, Expr::void()))
    }

    pub(super) fn random(&mut self, m: &syn::ExprMethodCall, hint: Option<&Ty>) -> Res<Expr> {
        let name = m.method.to_string();
        let id = name.as_str();
        let ty = if let Some(generic) = &m.turbofish {
            let Some(syn::GenericArgument::Type(t)) = generic.args.first() else {
                return Err("provide one output type for the PRNG".into());
            };
            count(id, generic.args.len(), 1)?;
            Some(self.random_type(t)?)
        } else {
            None
        };
        count(id, m.args.len(), usize::from(id != "gen"))?;
        let receiver = &m.receiver;
        let reference = syn::parse_quote!(&(#receiver));
        self.random_call(id, &reference, m.args.first(), ty, hint)
    }

    // Both service calls and trait-qualified calls arrive here. Pass the
    // original borrowed Prng through to the impl, never a second stream.
    pub(super) fn random_call(
        &mut self,
        id: &str,
        prng: &E,
        arg: Option<&E>,
        ty: Option<Ty>,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        if matches!(id, "gen" | "gen_len" | "gen_range") {
            if let Some(owner) = ty.as_ref().or(hint).filter(|t| t.data_name().is_some()) {
                let mut inputs = vec![prng];
                inputs.extend(arg);
                return self.random_generator(owner, id, inputs);
            }
        }
        match (id, arg) {
            ("gen", None) => generate(ty.or_else(|| hint.cloned()).unwrap_or(Ty::U64), None),
            ("gen_len", Some(arg)) if ty.is_none() || ty == Some(Ty::Bytes) => {
                let n = self.expr(arg, Some(&Ty::U32))?;
                Ok(host_expr("prng_bytes_new", vec![n], Ty::Bytes))
            }
            ("gen_range" | "u64_in_range", Some(arg))
                if ty.is_none() || (id == "gen_range" && ty == Some(Ty::U64)) =>
            {
                self.draw_range(arg)
            }
            ("fill", Some(arg)) => self.random_fill(arg, ty, prng),
            ("shuffle", Some(arg)) if !self.spec => {
                let (place, before) = self
                    .mutable_place(arg)
                    .map_err(|why| format!("shuffle expects &mut local, use let mut to declare the destination ({why})"))?;
                if ty.is_some_and(|t| t != before.ty) {
                    return Err(format!(
                        "type argument for shuffle does not match {:?}",
                        before.ty
                    ));
                }
                if before.ty.data_name().is_some() {
                    return self.random_receiver(id, Some(place), before, prng);
                }
                if !matches!(before.ty, Ty::Vec(_)) {
                    return Err("shuffle expects a Vec or an SDK Shuffle implementation".into());
                }
                let mut code = vec![];
                let shuffled = self.method(before, "to_shuffled", vec![], None)?;
                let shuffled = self.save(shuffled, &mut code);
                place.store(self, shuffled, &mut code);
                Ok(pattern::append(code, Expr::void()))
            }
            _ => Err(format!("unsupported PRNG method or type for {id}")),
        }
    }
}
