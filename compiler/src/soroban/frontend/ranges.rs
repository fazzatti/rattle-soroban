//! Range membership directly on a range expression. Infer a common
//! operand type before placing effects in Rust's evaluation order.
use super::*;

mod bounds;

impl Scope<'_> {
    pub(super) fn range_compare(&mut self, op: &str, a: Expr, b: Expr) -> Res<Expr> {
        if matches!(a.ty, Ty::Text(_)) {
            self.compare_text(op, a, b)
        } else {
            self.arithmetic(op, a, b)
        }
    }

    pub(super) fn range_contains(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        if m.method != "contains" {
            return Ok(None);
        }
        let E::Range(r) = borrows::strip(&m.receiver) else {
            return Ok(None);
        };
        count("range contains", m.args.len(), 1)?;
        let item = borrows::strip(&m.args[0]);
        let item = match item {
            E::Reference(reference) => &*reference.expr,
            e if self.reference_depth(e) > 0 => e,
            _ => return Err("range contains expects a shared reference".into()),
        };
        let fields = [r.start.as_deref(), r.end.as_deref(), Some(item)];
        // In (2..=36).contains(&base), base fixes the literal widths.
        // Keep the typed expression to avoid compiling the item twice.
        let mut values = [None, None, None];
        let mut ty = Ty::I32;
        for (i, &e) in fields.iter().enumerate() {
            let Some(e) = e else { continue };
            match e {
                E::Call(c) if word_ops::bare(e) => ty = word_ops::ty(&path(&c.func)?, Ty::I32),
                _ if nonzero::bare(e) => ty = Ty::NonZero(Box::new(Ty::I32)),
                _ if inference::flexible(e) || self.undecided(e) => continue,
                _ => {
                    let v = self.expr(e, None)?;
                    ty = v.ty.clone();
                    values[i] = Some(v);
                    break;
                }
            }
        }
        order::comparable(&ty)?;
        let mut code = vec![];
        for (e, slot) in fields.into_iter().zip(&mut values) {
            let Some(e) = e else { continue };
            let v = match slot.take() {
                Some(v) => v,
                None if matches!(ty, Ty::Text(_)) => self.expr(e, None)?,
                None => self.expression(e, Some(&ty))?,
            };
            // SDK calls accept an implicit byte-to-U32Val conversion.
            // Rust comparisons require the same primitive width.
            self.inference.constrain(&v, &ty);
            if v.ty != ty && !matches!((&v.ty, &ty), (Ty::Text(_), Ty::Text(_))) {
                return Err(format!("range operands expected {ty:?}, got {:?}", v.ty));
            }
            *slot = Some(self.save(v, &mut code));
        }
        let [lo, hi, item] = values;
        let item = item.unwrap();
        let mut inside = Expr::literal(Ty::Bool, 1);
        if let Some(start) = lo {
            inside = self.range_compare("<=", start, item.clone())?;
        }
        if let Some(end) = hi {
            let upper = if matches!(r.limits, syn::RangeLimits::Closed(_)) {
                "<="
            } else {
                "<"
            };
            let test = self.range_compare(upper, item, end)?;
            inside = self.arithmetic("&&", inside, test)?;
        }
        Ok(Some(pattern::append(code, inside)))
    }
}
