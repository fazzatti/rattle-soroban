//! Forward a freshly collected integer range into a single consuming
//! loop. Capture the endpoints where the producer ran. Only a sequence
//! whose sole observable use is iteration can skip allocation.
use super::*;
use quote::ToTokens;

fn producer(m: &MethodCall) -> Option<(&syn::ExprRange, &E)> {
    if !m.attrs.is_empty() || m.turbofish.is_some() || m.args.len() != 1 {
        return None;
    }
    if m.method == "extend" {
        if let E::Range(range) = strip_parens(&m.args[0]) {
            return Some((range, &m.receiver));
        }
    }
    let (E::Range(range), E::Closure(f)) = (strip_parens(&m.receiver), &m.args[0]) else {
        return None;
    };
    if m.method != "for_each"
        || f.inputs.len() != 1
        || f.capture.is_some()
        || f.asyncness.is_some()
        || f.constness.is_some()
        || f.movability.is_some()
        || f.lifetimes.is_some()
        || !f.attrs.is_empty()
        || !matches!(f.output, syn::ReturnType::Default)
    {
        return None;
    }
    let (syn::Pat::Ident(p), E::MethodCall(push)) = (&f.inputs[0], &*f.body) else {
        return None;
    };
    if p.by_ref.is_some()
        || p.subpat.is_some()
        || p.mutability.is_some()
        || !p.attrs.is_empty()
        || matches!(&*push.receiver, E::Path(v) if v.path.is_ident(&p.ident))
        || push.method != "push"
        || push.turbofish.is_some()
        || !push.attrs.is_empty()
        || push.args.len() != 1
        || !matches!(&push.args[0],E::Path(v) if v.path.is_ident(&p.ident) && v.qself.is_none())
    {
        return None;
    }
    Some((range, &push.receiver))
}

// Require the next and last use to be an owned traversal. Shadowing,
// borrowing, capturing or inspecting the buffer disqualifies the rewrite.
fn consumer<'a>(rest: &'a [syn::Stmt], name: &str) -> Option<(usize, &'a syn::ExprForLoop)> {
    let mut found = None;
    for (i, s) in rest.iter().enumerate() {
        if !borrows::mentions(s.to_token_stream(), name) {
            continue;
        }
        let syn::Stmt::Expr(E::ForLoop(f), _) = s else {
            return None;
        };
        if found.is_some()
            || !matches!(&*f.expr,E::Path(p) if p.path.is_ident(name))
            || borrows::mentions(f.body.to_token_stream(), name)
        {
            return None;
        }
        found = Some((i, f));
    }
    found
}

impl Scope<'_> {
    pub(in super::super) fn forward_range(
        &mut self,
        m: &MethodCall,
        rest: &[syn::Stmt],
        code: &mut Code,
    ) -> Res<Option<(usize, Traversal)>> {
        let Some((range, receiver)) = producer(m) else {
            return Ok(None);
        };
        let Ok(name) = path(receiver) else {
            return Ok(None);
        };
        let Some(&(slot, true)) = self.names.get(&name) else {
            return Ok(None);
        };
        let Ty::HeapVec(t) = &self.locals[slot as usize] else {
            return Ok(None);
        };
        // Match the complete initializer, including its assignment.
        // No intervening instruction can observe or replace this local.
        if !matches!(code.as_slice(),
            [..,Step::Call(Call{op:Op::Host(op),..}),Step::Call(Call{op:Op::Representation,..}),Step::Set(i)]
            if *i==slot && matches!(op.as_str(),"vec_new"|"bytes_new"))
            || self.undecided(receiver)
            || borrows::mentions(range.to_token_stream(), &name)
            || self.aliases.contains_key(&slot)
        {
            return Ok(None);
        }
        let Some((index, f)) = consumer(rest, &name) else {
            return Ok(None);
        };
        let t = t.as_ref().clone();
        let mut walk = Traversal::range(self, range, loop_bound(&f.attrs)?, false, None)?;
        if walk.item.as_ref().unwrap().ty != t {
            return Err("integer range and vector element type differ".into());
        }
        code.truncate(code.len() - 3);
        code.append(&mut walk.init);
        Ok(Some((index, walk)))
    }
}
