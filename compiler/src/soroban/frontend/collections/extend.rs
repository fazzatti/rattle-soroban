//! A repeated Rust operand is evaluated once even at width zero. Each
//! IntoVal conversion still happens at its own insertion, including for
//! private types that can observe prior insertions.
use super::*;

impl Scope<'_> {
    pub(in super::super) fn vector_repeat(
        &mut self,
        repeat: &syn::ExprRepeat,
        hint: Option<&Ty>,
        push: Option<Push>,
    ) -> Res<Expr> {
        let n = unsigned(&repeat.len)?;
        arrays::bounded(n)?;
        let t = match hint {
            Some(Ty::Vec(t)) => Some(self.collection_hint(t)),
            _ => None,
        };
        let value = self.expr(&repeat.expr, t.as_ref())?;
        let target = self.collection_type(&value.ty);
        self.defs.collection_encoder(&target)?;
        let mut code = vec![];
        let item = self.save(value, &mut code);
        let words = (0..n)
            .map(|_| self.collection_word(item.clone(), &target))
            .collect::<Res<_>>()?;
        Ok(pattern::append(
            code,
            self.vector_words(target, words, push)?,
        ))
    }
}
