//! Rust record and tuple updates replace a local value. They do not mutate
//! other copies of that record or the ledger entry it was read from.
use super::*;
use quote::ToTokens;
use std::borrow::Cow;

fn writes_local(code: &[Step], slot: u32) -> bool {
    code.iter().any(|step| match step {
        Step::Set(index) => *index == slot,
        Step::If(a, b) | Step::While(a, b) => writes_local(a, slot) || writes_local(b, slot),
        _ => false,
    })
}

impl Scope<'_> {
    // Named fields use map keys. Tuple fields stay in numeric order.
    fn members(&self, ty: &Ty) -> (bool, Cow<'_, Fields>) {
        match ty {
            Ty::Named(n) => match &self.defs.types[n] {
                Data::Struct(f) => (true, Cow::Borrowed(f)),
                Data::TupleStruct(f) => (false, Cow::Borrowed(f)),
                _ => (false, Cow::default()),
            },
            Ty::Tuple(items) => (
                false,
                Cow::Owned(
                    items
                        .iter()
                        .enumerate()
                        .map(|(i, t)| (i.to_string(), t.clone()))
                        .collect(),
                ),
            ),
            _ => (false, Cow::default()),
        }
    }

    pub(super) fn project(&self, v: Expr, key: String) -> Res<Expr> {
        let (_, fields) = self.members(&v.ty);
        let (_, ty) = fields
            .iter()
            .find(|(id, _)| id == &key)
            .ok_or_else(|| format!("unknown field {key} on {:?}", v.ty))?;
        Ok(Expr::call(Op::Field(key), vec![v], ty.clone()))
    }

    fn replace_member(&self, base: Expr, member: &str, value: Expr) -> Expr {
        let (named, fields) = self.members(&base.ty);
        let mut names = vec![];
        let mut values = vec![];
        for (id, ty) in fields.iter() {
            if named {
                names.push(id.clone());
            }
            values.push(if id == member {
                value.clone()
            } else {
                Expr::call(Op::Field(id.clone()), vec![base.clone()], ty.clone())
            });
        }
        Expr::call(Op::Pack(names), values, base.ty)
    }

    pub(super) fn assign(&mut self, mut lhs: &E, rhs: &E, op: Option<&str>) -> Res<Expr> {
        let mut members = vec![];
        while let E::Field(f) = lhs {
            members.push(f.member.to_token_stream().to_string());
            lhs = &f.base;
        }
        let key = path(lhs)?;
        let &(slot, true) = self.names.get(&key).ok_or("unknown assignment target")? else {
            return Err(format!("assigning to {key} needs let mut"));
        };
        let mut current = Expr::one(self.locals[slot as usize].clone(), Step::Get(slot));
        let mut parents = vec![];
        for id in members.into_iter().rev() {
            parents.push((current.clone(), id.clone()));
            current = self.project(current, id)?;
        }
        let expected = if matches!(op, Some("<<" | ">>")) {
            &Ty::U32
        } else {
            &current.ty
        };
        let mut code = vec![];
        let mut value = self.expr(rhs, Some(expected))?;
        // For primitive compound assignments Rust evaluates the RHS first.
        // A block there may change the same local before its old value or
        // any of its siblings are read. Pure local reads can stay on the stack.
        if (!parents.is_empty() || op.is_some()) && writes_local(&value.code, slot) {
            value = self.save(value, &mut code);
        }
        if let Some(op) = op {
            value = self.arithmetic(op, current, value)?;
        }
        for (parent, id) in parents.into_iter().rev() {
            value = self.replace_member(parent, &id, value);
        }
        code.extend(value.code);
        code.push(Step::Set(slot));
        code.extend(Expr::void().code);
        Ok(Expr { ty: Ty::Void, code })
    }
}
