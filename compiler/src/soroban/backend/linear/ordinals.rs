//! A checked SDK union can stay in the caller as its case index when
//! its only uses compare it with a unit variant. The original validator
//! still checks the vector, symbol, arity and every active payload field.
//! Its sorted symbol table also gives the index of the comparison constant.
use super::*;
use adapters::u32val;
use soroban_env_common::Symbol;

mod length;

type Cases = BTreeMap<String, Vec<Ty>>;

fn cases<'a>(defs: &'a Defs, ty: &Ty) -> Option<&'a Cases> {
    if let Ty::Named(name) = ty {
        if let Some(Data::Union(cases)) = defs.types.get(name) {
            return Some(cases);
        }
    }
    None
}

enum Action<'a> {
    Check(&'a Cases),
    Unit(usize),
    Equal(bool),
}

fn action<'a>(defs: &'a Defs, c: &Call) -> Option<Action<'a>> {
    match (&c.op, c.args.as_slice()) {
        (Op::Check, [t]) if *t == c.ret => Some(Action::Check(cases(defs, t)?)),
        (Op::Variant(tag), []) => {
            // Only replace a label the guest can encode without another
            // host call. In particular, preserve fallible symbol creation.
            Symbol::try_from_small_str(tag).ok()?;
            cases(defs, &c.ret)?
                .iter()
                .position(|(name, fields)| name == tag && fields.is_empty())
                .map(Action::Unit)
        }
        (Op::Arithmetic(op), [a, b])
            if a == b && c.ret == Ty::Bool && matches!(op.as_str(), "==" | "!=") =>
        {
            cases(defs, a)?;
            Some(Action::Equal(op == "=="))
        }
        _ => None,
    }
}

struct Argument<'a> {
    defs: &'a Defs,
    slot: u32,
    ty: &'a Ty,
}

impl Argument<'_> {
    fn comparison<'a>(&self, code: &'a [Step]) -> Option<(&'a Call, &'a Call)> {
        let ([Step::Get(i), Step::Call(unit), Step::Call(test), ..]
        | [Step::Call(unit), Step::Get(i), Step::Call(test), ..]) = code
        else {
            return None;
        };
        (*i == self.slot
            && &unit.ret == self.ty
            && test.args.first() == Some(self.ty)
            && matches!(action(self.defs, unit), Some(Action::Unit(_)))
            && matches!(action(self.defs, test), Some(Action::Equal(_))))
        .then_some((unit, test))
    }

    fn scan(&self, mut code: &[Step], selected: &mut BTreeSet<Call>) -> bool {
        while let Some((step, rest)) = code.split_first() {
            if let Some((unit, test)) = self.comparison(code) {
                selected.insert(unit.clone());
                selected.insert(test.clone());
                code = &code[3..];
                continue;
            }
            // Helpers are interned by typed call, not by program counter.
            // Reject competing uses of the constructors and comparisons
            // even when they are in a mutually exclusive branch.
            let valid = match step {
                Step::Get(i) | Step::Set(i) => *i != self.slot,
                Step::Call(c) => !records::touches(c, self.ty),
                Step::Block(inner) => self.scan(inner, selected),
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    self.scan(a, selected) && self.scan(b, selected)
                }
                _ => true,
            };
            if !valid {
                return false;
            }
            code = rest;
        }
        true
    }
}

pub(super) fn plan(p: &Program, spaces: &mut [Space]) {
    for (method, space) in p.methods.iter().zip(spaces) {
        let sig = &p.defs.functions[&method.name];
        if !sig.public || space.observes_handles || !p.defs.no_user_conversions() {
            continue;
        }
        // Preserve the original prologue, including its check order. A
        // second argument of this type would use the same Check helper.
        if !sig.args.iter().enumerate().all(|(i, (_, t))| {
            matches!(method.code.get(3 * i..3 * i + 3),
                Some([Step::Get(a), Step::Call(c), Step::Set(b)])
                    if a == b && *a as usize == i && c.op == Op::Check
                        && c.args == std::slice::from_ref(t) && &c.ret == t)
        }) {
            continue;
        }
        let (checks, body) = method.code.split_at(3 * sig.args.len());
        let checks = checks.iter().filter_map(|step| match step {
            Step::Call(c) => Some(c),
            _ => None,
        });
        for (i, check) in checks.enumerate() {
            let ty = &check.ret;
            if cases(&p.defs, ty).is_none()
                || records::contains(&sig.ret, ty)
                || sig.args.iter().filter(|(_, t)| t == ty).count() != 1
            {
                continue;
            }
            let arg = Argument {
                defs: &p.defs,
                slot: i as u32,
                ty,
            };
            let mut calls = BTreeSet::new();
            if !arg.scan(body, &mut calls) || calls.is_empty() {
                continue;
            }
            calls.insert(check.clone());
            // Never take a site with an existing descriptor or hidden
            // allocation. Other methods retain their own typed bindings.
            if calls
                .iter()
                .all(|c| matches!(space.helper(c), Helper::Typed(_)))
            {
                space.packed.extend(calls);
            }
        }
    }
}

pub(super) fn emit(body: &mut Body<'_>, c: &Call) -> bool {
    match action(body.defs, c) {
        Some(Action::Check(cases)) => {
            let ordinal = body.check_union(0, cases, None);
            body.ops(&[G(ordinal)]);
        }
        Some(Action::Unit(index)) => body.ops(&[K(u32val(index))]),
        Some(Action::Equal(eq)) => {
            body.ops(&[
                G(0),
                G(1),
                if eq { I::I64Eq } else { I::I64Ne },
                I::I64ExtendI32U,
            ]);
        }
        None => return false,
    }
    true
}

#[cfg(test)]
#[path = "../../../../tests/internal/ordinals.rs"]
mod tests;
