//! SDK collections are persistent host values. An in-place SDK operation
//! replaces the receiver's local binding with the updated host object.
//! An earlier clone keeps its original value.
use super::*;

pub(super) enum Use {
    Statement,
    Value,
    Presence(bool),
}

pub(super) fn updates(ty: &Ty, op: &str) -> bool {
    matches!(
        (ty, op),
        (
            Ty::Vec(_) | Ty::Bytes | Ty::Map(..),
            "set" | "remove" | "remove_unchecked"
        ) | (Ty::Vec(_) | Ty::Bytes, "insert" | "append" | "push_back")
            | (
                Ty::Vec(_) | Ty::Bytes,
                "pop_back" | "pop_back_unchecked" | "extend_from_slice" | "extend_from_array",
            )
            | (
                Ty::Vec(_),
                "try_pop_back"
                    | "try_pop_front"
                    | "try_pop_back_unchecked"
                    | "try_pop_front_unchecked",
            )
            | (
                Ty::Vec(_),
                "shuffle" | "push_front" | "pop_front" | "pop_front_unchecked"
            )
            | (
                Ty::Bytes,
                "insert_from_bytes" | "insert_from_slice" | "insert_from_array" | "copy_from_slice",
            )
            | (Ty::BytesN(_), "set")
    )
}

impl Scope<'_> {
    pub(super) fn temporary_update(
        &mut self,
        m: &syn::ExprMethodCall,
        receiver: Expr,
        op: &str,
    ) -> Res<Expr> {
        if matches!(&*m.receiver, E::Field(_) | E::Index(_) | E::Reference(_)) {
            return Err("bind the collection to a mutable local before updating it".into());
        }
        let id = self.locals.len() as u32;
        self.locals.push(receiver.ty);
        let mut code = receiver.code;
        code.push(Step::Set(id));
        let result = self.update_binding(m, id, op, Use::Value)?;
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }

    pub(super) fn mutate(&mut self, m: &syn::ExprMethodCall, usage: Use) -> Res<Option<Expr>> {
        if self.defs.contract.is_none() || self.spec || m.turbofish.is_some() {
            return Ok(None);
        }
        let mut receiver = &*m.receiver;
        while let E::Paren(p) = receiver {
            receiver = &p.expr;
        }
        let Ok(name) = path(receiver) else {
            return Ok(None);
        };
        let Some(&(index, mutable)) = self.names.get(&name) else {
            return Ok(None);
        };
        let ty = self.locals[index as usize].clone();
        let method = m.method.to_string();
        let op = method.as_str();
        if !updates(&ty, op) {
            return Ok(None);
        }
        if !mutable {
            return Err(format!(
                "{name}.{op} needs a mutable local. Use let mut {name}"
            ));
        }
        self.update_binding(m, index, op, usage).map(Some)
    }

    fn update_binding(
        &mut self,
        m: &syn::ExprMethodCall,
        index: u32,
        op: &str,
        usage: Use,
    ) -> Res<Expr> {
        let ty = self.locals[index as usize].clone();
        let receiver = Expr::one(ty.clone(), Step::Get(index));
        if op.starts_with("try_pop_") {
            count(op, m.args.len(), 0)?;
            return self.try_pop(receiver, index, op);
        }
        if let Some(item) = op.strip_prefix("pop_") {
            count(op, m.args.len(), 0)?;
            let pop = if item.starts_with("front") {
                "pop_front"
            } else {
                "pop_back"
            };
            let mut code = vec![];
            let value = self.method(receiver.clone(), item, vec![], None)?;
            let saved = self.save(value, &mut code);
            let mut update = self.method(receiver, pop, vec![], None)?.code;
            update.push(Step::Set(index));
            update.extend(saved.code.clone());
            if item.ends_with("_unchecked") {
                code.extend(update);
            } else {
                code.extend(Expr::call(Op::IsSome, vec![saved.clone()], Ty::Bool).code);
                code.push(Step::If(update, saved.code));
            }
            return Ok(Expr { ty: saved.ty, code });
        }
        let mut code = if op.starts_with("insert_from_") || op == "copy_from_slice" {
            self.splice(receiver, m)?
        } else if op.starts_with("extend_from_") {
            count(op, m.args.len(), 1)?;
            let (kind, host) = if ty == Ty::Bytes {
                ("bytes", "bytes_append")
            } else {
                ("vec", "vec_append")
            };
            let suffix = self
                .array_literal(kind, &m.args[0], Some(&ty))?
                .expect(&ty)?;
            calls::host_expr(host, vec![receiver, suffix], ty).code
        } else if op == "remove" {
            // The SDK returns Option<()> here, which has no distinct Soroban
            // wire encoding. A discarded remove is a no-op for a missing key.
            if matches!(usage, Use::Value) {
                return Err(
                    "use remove as a statement or call .is_some() or .is_none() on it".into(),
                );
            }
            count(op, m.args.len(), 1)?;
            let mut prefix = vec![];
            let t = match &ty {
                Ty::Map(k, _) => &**k,
                _ => &Ty::U32,
            };
            let arg = self.expr(&m.args[0], Some(t))?;
            let key = self.save(arg, &mut prefix);
            let (host, delete) = match &ty {
                Ty::Map(..) => ("map_has", "map_del"),
                Ty::Vec(_) => ("vec_len", "vec_del"),
                _ => ("bytes_len", "bytes_del"),
            };
            let present = if host == "map_has" {
                Expr::call(
                    Op::Host(host.into()),
                    vec![receiver.clone(), key.clone()],
                    Ty::Bool,
                )
            } else {
                let len = Expr::call(Op::Host(host.into()), vec![receiver.clone()], Ty::U32);
                self.arithmetic("<", key.clone(), len)?
            };
            let updated = Expr::call(Op::Host(delete.into()), vec![receiver.clone(), key], ty);
            if let Use::Presence(want_present) = usage {
                // Keep the Option<()> discriminator inside this expression.
                // Void cannot encode both None and Some(()) at the ABI.
                let flag = self.save(present, &mut prefix);
                prefix.extend(expr::branch(flag.clone(), updated, receiver)?.code);
                prefix.push(Step::Set(index));
                prefix.extend(
                    self.arithmetic("==", flag, Expr::literal(Ty::Bool, u8::from(want_present)))?
                        .code,
                );
                return Ok(Expr {
                    ty: Ty::Bool,
                    code: prefix,
                });
            }
            prefix.extend(expr::branch(present, updated, receiver)?.code);
            prefix
        } else {
            let op = match op {
                "remove_unchecked" => "remove",
                "shuffle" => "to_shuffled",
                _ => op,
            };
            let value = self.method(receiver, op, m.args.iter().collect(), None)?;
            value.expect(&ty)?.code
        };
        code.push(Step::Set(index));
        code.extend(Expr::void().code);
        Ok(Expr { ty: Ty::Void, code })
    }
}
