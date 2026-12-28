//! Exhaustiveness for primitive integers, including signed endpoints and
//! the exclusive upper bound. Widen to 256 bits before stepping past MAX.
use super::*;
use ethnum::I256 as Wide;

#[derive(PartialEq)]
pub(super) struct Span {
    ty: Ty,
    lo: Wide,
    hi: Wide,
}

fn domain(ty: &Ty) -> (Wide, Wide) {
    let (lo, hi) = ty.bounds();
    (lo.parse().unwrap(), hi.parse().unwrap())
}

pub(super) fn covers(mut spans: Vec<&Span>) -> bool {
    let Some(first) = spans.first() else {
        return false;
    };
    let (mut pos, end) = domain(&first.ty);
    spans.sort_by_key(|s| s.lo);
    for s in spans {
        if s.lo > pos {
            return false;
        }
        pos = pos.max(s.hi + 1);
    }
    pos > end
}

impl Scope<'_> {
    fn endpoint(&mut self, ty: &Ty, value: &E) -> Res<Wide> {
        let e = self.expr(value, Some(ty))?;
        match e.code.as_slice() {
            [Step::Call(Call {
                op: Op::Literal(n), ..
            })] => Ok(n.parse().unwrap()),
            _ => Err("use literal integers or integer constants in range patterns".into()),
        }
    }

    pub(super) fn scalar_pattern(&mut self, value: &Expr, constant: &E) -> Res<(Pattern, Expr)> {
        if !value.ty.primitive() {
            let c = self.expr(constant, Some(&value.ty))?;
            let case = match c.code.as_slice() {
                [Step::Call(Call {
                    op: Op::Literal(bit),
                    ..
                })] if value.ty == Ty::Bool => Case::Variant((bit == "1").to_string(), 2),
                _ => Case::Partial(constant.to_token_stream().to_string()),
            };
            return Ok((vec![case], self.arithmetic("==", value.clone(), c)?));
        }
        let n = self.endpoint(&value.ty, constant)?;
        let test = self.arithmetic("==", value.clone(), Expr::literal(value.ty.clone(), n))?;
        Ok((
            vec![Case::Integer(Box::new(Span {
                ty: value.ty.clone(),
                lo: n,
                hi: n,
            }))],
            test,
        ))
    }

    pub(super) fn interval(&mut self, value: &Expr, r: &syn::ExprRange) -> Res<(Pattern, Expr)> {
        if !value.ty.primitive() {
            return Err("range patterns need primitive integers".into());
        }
        let (mut lo, mut hi) = domain(&value.ty);
        let mut test = None;
        if let Some(start) = &r.start {
            lo = self.endpoint(&value.ty, start)?;
            test =
                Some(self.arithmetic(">=", value.clone(), Expr::literal(value.ty.clone(), lo))?);
        }
        if let Some(end) = &r.end {
            hi = self.endpoint(&value.ty, end)?;
            if matches!(r.limits, syn::RangeLimits::HalfOpen(_)) {
                hi -= 1;
            }
            if hi < lo {
                return Err("empty range pattern".into());
            }
            let high = self.arithmetic("<=", value.clone(), Expr::literal(value.ty.clone(), hi))?;
            test = Some(match test {
                Some(low) => then(low, high),
                None => high,
            });
        }
        Ok((
            vec![Case::Integer(Box::new(Span {
                ty: value.ty.clone(),
                lo,
                hi,
            }))],
            test.unwrap(),
        ))
    }
}
