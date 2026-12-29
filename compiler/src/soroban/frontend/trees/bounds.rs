//! Rust ranges operate on keys, not map positions. Evaluate each endpoint
//! just once even when the source is empty. The selected values keep their
//! original positions and mutable locations in the source map.
use super::*;

pub(in crate::soroban::frontend) struct Bounds {
    lower: Option<(Expr, bool)>,
    upper: Option<(Expr, bool)>,
}

impl Bounds {
    pub(in crate::soroban::frontend) fn includes(&self, key: Expr) -> Expr {
        let below = match &self.upper {
            None => flag(true),
            Some((end, inclusive)) => compare(
                if *inclusive { "<=" } else { "<" },
                key.clone(),
                end.clone(),
            ),
        };
        match &self.lower {
            None => below,
            Some((start, inclusive)) => {
                let above = compare(if *inclusive { ">=" } else { ">" }, key, start.clone());
                select(above, below, flag(false))
            }
        }
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn key_bounds(
        &mut self,
        base: &Expr,
        range: &E,
        checked: bool,
        code: &mut Code,
    ) -> Res<Bounds> {
        let (lo, hi) = match borrows::strip(range) {
            E::Range(r) => (
                r.start.as_deref().map(|v| (v, true)),
                r.end
                    .as_deref()
                    .map(|v| (v, matches!(r.limits, syn::RangeLimits::Closed(_)))),
            ),
            E::Tuple(p) if p.elems.len() == 2 => {
                let [lo, hi] = self.bound_pair(p, parts(&base.ty).0, None)?;
                (lo, hi)
            }
            _ => return Err("an ordered collection range needs Rust range bounds".into()),
        };
        let mut save = |(arg, included): (&E, bool)| {
            let v = self.expr(arg, Some(parts(&base.ty).0))?;
            Ok::<_, String>((self.save(v, code), included))
        };
        let lower = lo.map(&mut save).transpose()?;
        let upper = hi.map(save).transpose()?;
        if let (true, Some((a, inc_a)), Some((b, inc_b))) = (checked, &lower, &upper) {
            // A fresh empty tree has no root on which to search.
            let ordered = compare(
                if *inc_a || *inc_b { "<=" } else { "<" },
                a.clone(),
                b.clone(),
            );
            slices::require(
                code,
                select(compare("==", len(base), num(0)), flag(true), ordered),
            );
        }
        Ok(Bounds { lower, upper })
    }
}
