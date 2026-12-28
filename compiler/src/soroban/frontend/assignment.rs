//! Rust record and tuple updates replace a local value. They do not mutate
//! other copies of that record or the ledger entry it was read from.
use super::*;
use quote::ToTokens;
use std::borrow::Cow;

// A primitive compound assignment evaluates the RHS first. An
// overloaded assignment evaluates the place before its operand.
pub(super) fn place_first(op: Option<&str>, lhs: &Ty, rhs: &Ty) -> bool {
    op.is_some()
        && (lhs.arithmetic_wrapper().is_some()
            || *lhs == Ty::OwnedText
            || matches!(lhs, Ty::NonZero(_))
            || matches!(rhs, Ty::NonZero(_)))
}

pub(super) fn writes_local(code: &[Step], slot: u32) -> bool {
    code.iter().any(|step| match step {
        Step::Set(index) => *index == slot,
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            writes_local(a, slot) || writes_local(b, slot)
        }
        Step::Block(body) => writes_local(body, slot),
        _ => false,
    })
}

impl Scope<'_> {
    // Named fields use map keys. Tuple fields stay in numeric order.
    fn members<'a>(&'a self, ty: &'a Ty) -> (bool, Cow<'a, Fields>) {
        if let Some((fields, named)) = self.defs.record_fields(ty) {
            return (named, fields);
        }
        match ty {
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

    pub(super) fn member_type(&self, ty: &Ty, key: &str) -> Option<Ty> {
        let ty = boxed::target(ty);
        if let Some((_, t)) = ty.arithmetic_wrapper() {
            return (key == "0").then(|| t.clone());
        }
        let (_, fields) = self.members(ty);
        fields
            .iter()
            .find(|(id, _)| id == key)
            .map(|(_, t)| t.clone())
    }

    pub(super) fn project(&self, v: Expr, key: String) -> Res<Expr> {
        let v = boxed::peel(v);
        if let Ty::SolStruct(name) = &v.ty {
            let (i, (_, ty)) = self.defs.names.solidity[name]
                .iter()
                .enumerate()
                .find(|(_, (id, _))| id == &key)
                .ok_or_else(|| format!("unknown field {key} on {name}"))?;
            return Ok(solidity::project(v, i, ty.clone()));
        }
        let ty = self
            .member_type(&v.ty, &key)
            .ok_or_else(|| format!("unknown field {key} on {:?}", v.ty))?;
        if v.ty.arithmetic_wrapper().is_some() {
            return Ok(v.array_view(ty));
        }
        Ok(Expr::call(Op::Field(key), vec![v], ty))
    }

    pub(super) fn replace_member(&self, base: Expr, member: &str, value: Expr) -> Expr {
        self.replace_members(base, &[(member, value)])
    }

    pub(super) fn replace_members(&self, base: Expr, changes: &[(&str, Expr)]) -> Expr {
        if matches!(base.ty, Ty::Boxed(_) | Ty::Pinned(_)) {
            return boxed::update(base, |v| self.replace_members(v, changes));
        }
        if base.ty.arithmetic_wrapper().is_some() {
            return changes[0].1.clone().array_view(base.ty);
        }
        if let Ty::SolStruct(name) = &base.ty {
            let fields = self.defs.names.solidity[name].iter().enumerate();
            return solidity::pack(
                base.ty.clone(),
                fields.map(|(i, (key, ty))| {
                    changes
                        .iter()
                        .find(|(id, _)| key == id)
                        .map(|(_, v)| v.clone())
                        .unwrap_or_else(|| solidity::project(base.clone(), i, ty.clone()))
                }),
            );
        }
        let (named, fields) = self.members(&base.ty);
        let mut names = vec![];
        let mut values = vec![];
        for (id, ty) in fields.iter() {
            if named {
                names.push(id.clone());
            }
            values.push(
                if let Some((_, value)) = changes.iter().find(|(field, _)| id == field) {
                    value.clone()
                } else {
                    Expr::call(Op::Field(id.clone()), vec![base.clone()], ty.clone())
                },
            );
        }
        drop(fields);
        Expr::call(Op::Pack(names), values, base.ty)
    }

    pub(super) fn assign_operand(&mut self, rhs: &E, expected: &Ty, op: Option<&str>) -> Res<Expr> {
        match op {
            Some("+") if *expected == Ty::OwnedText => self.string_rhs(rhs),
            Some(_) if expected.arithmetic_wrapper().is_some() => self.wrapper_rhs(rhs, expected),
            Some(op) => self.divisor_operand(rhs, expected, op),
            None => self.expr(rhs, Some(expected)),
        }
    }

    pub(super) fn compound_op(&mut self, op: &str, current: Expr, value: Expr) -> Res<Expr> {
        if current.ty == Ty::SolUint256 {
            self.sol_math(op, current, value)
        } else if current.ty == Ty::OwnedText && op == "+" {
            Ok(owned_text::join(current, value))
        } else if current.ty.arithmetic_wrapper().is_some() {
            self.wrapper_op(op, current, value)
        } else {
            let ty = current.ty.clone();
            self.arithmetic(op, current, value)?.expect(&ty)
        }
    }

    pub(super) fn assign(&mut self, mut lhs: &E, rhs: &E, op: Option<&str>) -> Res<Expr> {
        if self.spec {
            return Err("use a pure specification expression without assignments".into());
        }
        if let Some(out) = self.indirect_assignment(lhs, rhs, op)? {
            return Ok(out);
        }
        if let E::Index(ix) = lhs {
            return self.array_assign(ix, rhs, op);
        }
        let mut members = vec![];
        while let E::Field(f) = lhs {
            members.push(f.member.to_token_stream().to_string());
            lhs = &f.base;
        }
        while let E::Paren(p) = lhs {
            lhs = &p.expr;
        }
        if let E::Unary(u) = lhs {
            if matches!(u.op, syn::UnOp::Deref(_)) {
                lhs = &u.expr;
            }
        }
        let key = path(lhs)?;
        if let Some(sdk::Handle::Client(client)) = self.handles.get(&key) {
            let slot = client
                .writable
                .ok_or_else(|| format!("assigning to {key} needs let mut"))?;
            if self.loaned.contains(&slot) {
                return Err("cannot retarget a borrowed SDK client".into());
            }
            if op.is_none() && members == ["env"] {
                self.require_env(Some(rhs))?;
                return Ok(Expr::void());
            }
            if op.is_some() || members != ["address"] {
                return Err("a generated client accepts assignment to address or env".into());
            }
            let mut code = self.expr(rhs, Some(&Ty::Address))?.code;
            code.push(Step::Set(slot));
            return Ok(pattern::append(code, Expr::void()));
        }
        let &(slot, true) = self.names.get(&key).ok_or("unknown assignment target")? else {
            return Err(format!("assigning to {key} needs let mut"));
        };
        self.available(slot)?;
        if self.aliases.contains_key(&slot) && members.is_empty() {
            return Err("write through this reference with *".into());
        }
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
        let mut value =
            if self.undecided(lhs) && !expr::bare(rhs) && !matches!(op, Some("<<" | ">>")) {
                let value = self.expr(rhs, None)?;
                let value = match expected.arithmetic_wrapper() {
                    Some((owner, _)) if op.is_some() && value.ty.primitive() => {
                        let ty = word_ops::ty(owner, value.ty.clone());
                        value.array_view(ty)
                    }
                    _ => value,
                };
                self.inference.constrain(&current, &value.ty);
                value.expect(expected)?
            } else {
                self.assign_operand(rhs, expected, op)?
            };
        // For primitive compound assignments Rust evaluates the RHS first.
        // A block there may change the same local before its old value or
        // any of its siblings are read. Pure local reads can stay on the stack.
        if (!parents.is_empty() || op.is_some()) && writes_local(&value.code, slot) {
            value = self.save(value, &mut code);
        }
        if let Some(op) = op {
            value = self.compound_op(op, current, value)?;
        }
        for (parent, id) in parents.into_iter().rev() {
            value = self.replace_member(parent, &id, value);
        }
        let grows = op == Some("+") && value.ty == Ty::OwnedText;
        let capacity = if grows {
            None
        } else {
            self.replace_capacity(slot, rhs, &value)?
        };
        code.extend(value.code);
        code.push(Step::Set(slot));
        if grows {
            self.grow_capacity(slot, &mut code)?;
        }
        if let Some((id, cap)) = capacity {
            slices::assign(&mut code, id, cap);
        }
        self.write_back(slot, &mut code);
        code.extend(Expr::void().code);
        Ok(Expr { ty: Ty::Void, code })
    }
}
