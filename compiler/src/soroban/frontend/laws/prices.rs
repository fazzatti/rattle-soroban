//! Specify rounding independently of the body. The same predicates serve
//! conversions, previews and state-changing operations at a named quote.
//! Zero-amount paths can omit the balance call altogether.
use super::*;

impl Scope<'_> {
    pub(super) fn price(&mut self, name: &str, args: &[&E]) -> Res<E> {
        count(name, args.len(), 5)?;
        let (q, x, supply, scale, assets) = (args[0], args[1], args[2], args[3], args[4]);
        for e in args {
            self.expr(e, Some(&Ty::I128))?.expect(&Ty::I128)?;
        }
        let shares: E = expr!((#supply as I256 + #scale as I256));
        let pool: E = expr!((#assets as I256 + 1));
        let (numerator, denominator, ceil) = match name {
            "vault::deposit_floor" => (shares, pool, false),
            "vault::mint_ceil" => (pool, shares, true),
            "vault::withdraw_ceil" => (shares, pool, true),
            "vault::redeem_floor" => (pool, shares, false),
            _ => return Err(format!("unknown vault price rule {name}")),
        };
        self.lemmas.insert(Lemma::Price);
        let product: E = expr!((#x as I256 * #numerator));
        let expected: E = if ceil {
            expr!((#product + (#denominator - 1)) / #denominator)
        } else {
            expr!(#product / #denominator)
        };
        // These guards establish the hypotheses of the interval lemma
        // for the actual quote. A negative divisor can never earn it.
        // Bound each adjusted reserve to the checked i128 guest range.
        Ok(expr!((#x == 0 && #q == 0)
            || (#x > 0 && #supply >= 0 && #scale > 0 && #assets >= 0
                && #assets < i128::MAX && #supply <= i128::MAX - #scale
                && #q as I256 == #expected)))
    }
}
