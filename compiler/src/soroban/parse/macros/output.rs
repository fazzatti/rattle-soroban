//! Repeat each output group in lockstep over the captures still
//! dimensioned at this nesting level. A scalar captured outside the
//! repetition may be used at each index without driving the count.
use super::*;
use grammar::{Node, Repeat};
use matcher::{Bindings, Value};

fn length(r: &Repeat, bindings: &Bindings, indices: &[usize]) -> syn::Result<usize> {
    let mut size = None;
    for name in &r.names {
        if let Value::Many(items) = bindings[name].at(indices) {
            if size.replace(items.len()).is_some_and(|n| n != items.len()) {
                return Err(Error::new(
                    r.span,
                    "repeated macro variables have different lengths",
                ));
            }
        }
    }
    let len = size.ok_or_else(|| {
        Error::new(
            r.span,
            "a macro repetition requires a variable at this depth",
        )
    })?;
    if (r.op == '?' && len > 1) || (r.op == '+' && len == 0) {
        return Err(Error::new(
            r.span,
            "macro repetition count is incompatible with its operator",
        ));
    }
    Ok(len)
}

pub(super) struct Emit<'a> {
    pub bindings: &'a Bindings,
    pub mark: usize,
    pub limits: &'a mut Limits,
    pub marks: &'a mut hygiene::Marks,
}
impl Emit<'_> {
    pub fn transcribe(
        &mut self,
        nodes: &[Node],
        indices: &mut Vec<usize>,
    ) -> syn::Result<TokenStream> {
        let mut out = TokenStream::new();
        for node in nodes {
            match node {
                Node::Token(t) => {
                    self.limits.charge(token_cost(t), t.span())?;
                    out.extend([self.marks.mark(t.clone(), self.mark)]);
                }
                Node::Group(d, span, inner) => {
                    self.limits.charge(1, *span)?;
                    out.extend([group(*d, *span, self.transcribe(inner, indices)?)]);
                }
                Node::Variable(id, _) => {
                    let Value::Single(v, n) = self.bindings[&id.to_string()].at(indices) else {
                        return Err(Error::new(
                            id.span(),
                            format!("macro variable {id} is still repeating at this depth"),
                        ));
                    };
                    self.limits.charge(*n, id.span())?;
                    out.extend(v.clone());
                }
                Node::Repeat(r) => {
                    let count = length(r, self.bindings, indices)?;
                    let cost = 1 + r.separator.iter().map(token_cost).sum::<usize>();
                    for i in 0..count {
                        // Charge an iteration even for an empty template.
                        self.limits.charge(cost, r.span)?;
                        if i != 0 {
                            out.extend(r.separator.iter().cloned());
                        }
                        indices.push(i);
                        out.extend(self.transcribe(&r.body, indices)?);
                        indices.pop();
                    }
                }
            }
        }
        Ok(out)
    }
}
