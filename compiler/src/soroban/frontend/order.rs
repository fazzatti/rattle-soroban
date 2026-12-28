//! Local, three-way Rust comparisons, including lazy tie breakers.
use super::*;
use expr::select;
use slices::compare;

pub(super) fn variant(id: &str) -> Option<i32> {
    match id.strip_prefix("cmp::").unwrap_or(id) {
        "Ordering::Less" => Some(-1),
        "Ordering::Equal" => Some(0),
        "Ordering::Greater" => Some(1),
        _ => None,
    }
}

pub(super) fn value(n: i32) -> Expr {
    Expr::literal(Ty::Ordering, n)
}

pub(super) fn comparable(ty: &Ty) -> Res<()> {
    if ty.integer().is_some() || matches!(ty, Ty::NonZero(_) | Ty::Wrapping(_) | Ty::Saturating(_))
    {
        return Ok(());
    }
    match ty {
        // The SDK delegates these comparisons to the host's Val order.
        Ty::Bool
        | Ty::Char
        | Ty::Address
        | Ty::MuxedAddress
        | Ty::Bytes
        | Ty::BytesN(_)
        | Ty::Text(_)
        | Ty::String
        | Ty::Symbol
        | Ty::Map(..)
        | Ty::Vec(_) => Ok(()),
        // A Rust tuple, array or slice is lexicographically ordered only
        // when the ordering of every element agrees with its wire order.
        Ty::Array(t, _) | Ty::Slice(t, _) | Ty::HeapVec(t) => comparable(t),
        Ty::Tuple(items) => items.iter().try_for_each(comparable),
        _ => Err("use a boolean, integer comparison key or ordered SDK value".into()),
    }
}

// The operands have already been evaluated in source order.
pub(super) fn cmp(a: Expr, b: Expr) -> Expr {
    select(
        compare("<", a.clone(), b.clone()),
        value(-1),
        select(compare("==", a, b), value(0), value(1)),
    )
}

impl Scope<'_> {
    // Compare tuple keys by Rust field order so the verifier sees
    // each tie-breaker, without introducing an opaque object comparison.
    pub(super) fn ordered_before(&self, left: Expr, right: Expr, or_equal: bool) -> Res<Expr> {
        let op = if or_equal { "<=" } else { "<" };
        if !matches!(left.ty, Ty::Tuple(_)) {
            return Ok(compare(op, left, right));
        }
        let mut stack = vec![(left, right)];
        let mut result = None;
        while let Some((a, b)) = stack.pop() {
            if let Ty::Tuple(fields) = &a.ty {
                for index in 0..fields.len() {
                    let key = index.to_string();
                    stack.push((
                        self.project(a.clone(), key.clone())?,
                        self.project(b.clone(), key)?,
                    ));
                }
            } else {
                result = Some(match result {
                    None => compare(op, a, b),
                    Some(tie) => {
                        select(compare("==", a.clone(), b.clone()), tie, compare("<", a, b))
                    }
                });
            }
        }
        Ok(result.unwrap_or(Expr::literal(Ty::Bool, u8::from(or_equal))))
    }

    pub(super) fn ordering_method(
        &mut self,
        recv: &Expr,
        method: &str,
        args: &[&E],
    ) -> Res<Option<Expr>> {
        if let [arg] = args {
            let op = match method {
                "lt" => "<",
                "gt" => ">",
                "le" => "<=",
                "ge" => ">=",
                "eq" => "==",
                "ne" => "!=",
                "min" | "max" if recv.ty.integer().is_none() => method,
                _ => "",
            };
            if !op.is_empty() {
                let other = self.expr(arg, Some(&recv.ty))?;
                return self.arithmetic(op, recv.clone(), other).map(Some);
            }
        }
        let word = match &recv.ty {
            Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) => Some(t.as_ref()),
            _ => None,
        };
        if method == "clamp" && !recv.ty.primitive() && comparable(&recv.ty).is_ok() {
            count(method, args.len(), 2)?;
            let mut code = vec![];
            let x = self.save(recv.clone(), &mut code);
            let low = self.expr(args[0], Some(&recv.ty))?;
            let low = self.save(low, &mut code);
            let high = self.expr(args[1], Some(&recv.ty))?;
            let high = self.save(high, &mut code);
            let ordered = self.arithmetic("<=", low.clone(), high.clone())?;
            code.extend(Expr::call(Op::Assert, vec![ordered], Ty::Void).code);
            code.push(Step::Drop);
            // Preserve the receiver's handle at either equal bound.
            let bounded = self.arithmetic("min", self.arithmetic("max", low, x)?, high)?;
            return Ok(Some(pattern::append(code, bounded)));
        }
        if matches!(method, "cmp" | "partial_cmp") {
            comparable(word.unwrap_or(&recv.ty))?;
            count(method, args.len(), 1)?;
            let mut code = vec![];
            let a = self.save(recv.clone(), &mut code);
            let other = self.expr(args[0], Some(&recv.ty))?;
            let b = self.save(other, &mut code);
            let v = if let Some(t) = word {
                cmp(a.array_view(t.clone()), b.array_view(t.clone()))
            } else {
                cmp(a, b)
            };
            let out = if method == "partial_cmp" {
                outcomes::wrap(v, &Ty::Ordering.optional())
            } else {
                v
            };
            return Ok(Some(pattern::append(code, out)));
        }
        if recv.ty != Ty::Ordering {
            return Ok(None);
        }
        let mut code = vec![];
        let a = self.save(recv.clone(), &mut code);
        let result = match (method, args) {
            ("is_eq" | "is_ne" | "is_lt" | "is_gt" | "is_le" | "is_ge", []) => {
                let op = match method {
                    "is_eq" => "==",
                    "is_ne" => "!=",
                    "is_lt" => "<",
                    "is_gt" => ">",
                    "is_le" => "<=",
                    _ => ">=",
                };
                compare(op, a, value(0))
            }
            ("reverse", []) => cmp(value(0), a),
            ("then" | "then_with", [arg]) => {
                let tie = if method == "then" {
                    let order = self.expr(arg, Some(&Ty::Ordering))?;
                    self.save(order, &mut code)
                } else {
                    self.callback(arg, vec![], false, Some(&Ty::Ordering))?
                };
                select(compare("==", a.clone(), value(0)), tie, a)
            }
            _ => return Err("invalid operation on Ordering".into()),
        };
        Ok(Some(pattern::append(code, result)))
    }
}
