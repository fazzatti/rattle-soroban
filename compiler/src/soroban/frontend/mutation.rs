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
    if *ty == Ty::OwnedText {
        return owned_text::updates(op);
    }
    if matches!(ty, Ty::BinaryHeap(_)) {
        return heap::priority::updates(op);
    }
    if matches!(ty, Ty::HeapList(_)) {
        return heap::list::updates(op);
    }
    if matches!(ty, Ty::HeapDeque(_)) {
        return heap::deque::updates(op);
    }
    if trees::updates(ty, op) {
        return true;
    }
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
                "extend" | "shuffle" | "push_front" | "pop_front" | "pop_front_unchecked"
            )
            | (
                Ty::Bytes,
                "insert_from_bytes" | "insert_from_slice" | "insert_from_array" | "copy_from_slice",
            )
            | (
                Ty::Array(..) | Ty::Slice(..) | Ty::HeapVec(_),
                "swap"
                    | "reverse"
                    | "fill"
                    | "fill_with"
                    | "copy_from_slice"
                    | "clone_from_slice"
                    | "swap_with_slice"
                    | "copy_within"
                    | "rotate_left"
                    | "rotate_right"
                    | "sort"
                    | "sort_by"
                    | "sort_by_key"
                    | "sort_by_cached_key"
                    | "sort_unstable"
                    | "sort_unstable_by"
                    | "sort_unstable_by_key"
                    | "make_ascii_lowercase"
                    | "make_ascii_uppercase"
            )
            | (
                Ty::Option(_) | Ty::LocalOption(_),
                "take"
                    | "take_if"
                    | "replace"
                    | "insert"
                    | "get_or_insert"
                    | "get_or_insert_with"
                    | "get_or_insert_default"
            )
            | (
                Ty::HeapVec(_),
                "push"
                    | "pop"
                    | "insert"
                    | "remove"
                    | "swap_remove"
                    | "clear"
                    | "truncate"
                    | "split_off"
                    | "append"
                    | "extend"
                    | "extend_from_slice"
                    | "extend_from_within"
                    | "pop_if"
                    | "retain"
                    | "retain_mut"
                    | "dedup"
                    | "dedup_by"
                    | "dedup_by_key"
                    | "resize"
                    | "resize_with"
                    | "reserve"
                    | "reserve_exact"
                    | "try_reserve"
                    | "try_reserve_exact"
                    | "shrink_to"
                    | "shrink_to_fit"
            )
            | (Ty::BytesN(_), "set")
            | (
                Ty::U8 | Ty::Char | Ty::Text(_),
                "make_ascii_lowercase" | "make_ascii_uppercase"
            )
    )
}

impl Scope<'_> {
    pub(super) fn temporary_update(
        &mut self,
        m: &syn::ExprMethodCall,
        receiver: Expr,
        op: &str,
    ) -> Res<Expr> {
        if matches!(
            borrows::strip(&m.receiver),
            E::Field(_) | E::Index(_) | E::Reference(_)
        ) {
            return Err("bind the collection to a mutable local before updating it".into());
        }
        let id = self.locals.len() as u32;
        let capacity = self.capacity_origin(&m.receiver, &receiver, id);
        self.locals.push(receiver.ty);
        let mut code = receiver.code;
        code.push(Step::Set(id));
        self.bind_capacity(id, capacity, &mut code);
        let result = self.update_binding(m, id, op, Use::Value)?;
        code.extend(result.code);
        Ok(Expr {
            ty: result.ty,
            code,
        })
    }

    // A projected receiver is itself an exclusive borrow. Use the same
    // place machinery as a named reference so updates cannot disappear
    // into a temporary or evaluate an index twice.
    fn projected_update(
        &mut self,
        m: &syn::ExprMethodCall,
        receiver: &E,
        usage: Use,
    ) -> Res<Option<Expr>> {
        use quote::ToTokens;
        let op = m.method.to_string();
        let (owner, member) = match receiver {
            E::Field(f)
                if matches!(borrows::strip(&f.base),E::MethodCall(m) if slices::ordering::selection(m))
                    && updates(&Ty::Slice(Box::new(Ty::U32), 0), &op) =>
            {
                let (place, input) = self.selection_field(f)?.unwrap();
                return self.mutate_place(m, &op, usage, place, input);
            }
            E::Field(f) => (&*f.base, Some(f.member.to_token_stream().to_string())),
            E::Index(ix) => (&*ix.expr, None),
            E::MethodCall(c)
                if matches!(
                    c.method.to_string().as_str(),
                    "unwrap"
                        | "expect"
                        | "unwrap_err"
                        | "expect_err"
                        | "write"
                        | "write_copy_of_slice"
                        | "write_clone_of_slice"
                        | "into_remainder"
                        | "push_mut"
                        | "insert_mut"
                        | "as_flattened_mut"
                ) && (updates(&Ty::Slice(Box::new(Ty::U32), 0), &op)
                    || updates(&Ty::U8, &op)) =>
            {
                let Some((place, input)) = self.access(receiver)? else {
                    return Ok(None);
                };
                return self.mutate_place(m, &op, usage, place, input);
            }
            _ => return Ok(None),
        };
        let Some(&(slot, _)) = path(owner)
            .ok()
            .as_ref()
            .and_then(|name| self.names.get(name))
        else {
            return Ok(None);
        };
        let ty = if let Some(key) = member {
            let Ok(projection) = self.project(self.get(slot), key) else {
                return Ok(None);
            };
            projection.ty
        } else {
            let Some((inner, n)) = self.locals[slot as usize].sequence() else {
                return Ok(None);
            };
            if matches!(receiver,E::Index(ix) if matches!(&*ix.index,E::Range(_))) {
                Ty::Slice(Box::new(inner.clone()), n)
            } else {
                inner.clone()
            }
        };
        if !updates(&ty, &op) {
            return Ok(None);
        }
        let (place, input) = self.access(&syn::parse_quote!(&mut #receiver))?.unwrap();
        self.mutate_place(m, &op, usage, place, input)
    }

    fn mutate_place(
        &mut self,
        m: &syn::ExprMethodCall,
        op: &str,
        usage: Use,
        place: borrows::Place,
        input: Expr,
    ) -> Res<Option<Expr>> {
        if !updates(&input.ty, op) {
            return Err(format!("unsupported mutable receiver for {op}"));
        }
        let root = place.slot;
        self.loaned.insert(root);
        let id = self.locals.len() as u32;
        let mut code = vec![];
        self.save(input, &mut code);
        self.aliases.insert(id, place);
        let result = self.update_binding(m, id, op, usage)?;
        code.extend(result.code);
        self.write_back(id, &mut code);
        self.aliases.remove(&id);
        self.loaned.remove(&root);
        Ok(Some(Expr {
            ty: result.ty,
            code,
        }))
    }

    pub(super) fn mutate(&mut self, m: &syn::ExprMethodCall, usage: Use) -> Res<Option<Expr>> {
        if self.spec || !self.accepts_update_parameters(m)? {
            return Ok(None);
        }
        let mut receiver = borrows::strip(&m.receiver);
        if let E::Reference(r) = receiver {
            if r.mutability.is_some() {
                receiver = borrows::strip(&r.expr);
            }
        }
        // Calling through an extracted reference or dereferenced Box is
        // a write to its owner. Never silently update a detached copy.
        if let Some(ty) = self.receiver_type(receiver) {
            let op = m.method.to_string();
            // An array's SDK Fill implementation precedes deref to
            // [u8] for slice::fill. Keep ordinary fill(byte) here.
            if op == "fill"
                && matches!(&ty, Ty::Array(t, _) if **t == Ty::U8)
                && matches!(
                    m.args.first().and_then(|arg| self.handle(arg)),
                    Some(sdk::Handle::Service("prng"))
                )
            {
                return Ok(None);
            }
            if (matches!(receiver, E::MethodCall(_) | E::Try(_) | E::Unary(_))
                || matches!(ty, Ty::Boxed(_) | Ty::Pinned(_)))
                && updates(boxed::target(&ty), &op)
            {
                let (place, value) = match receiver {
                    E::MethodCall(_) | E::Try(_) => self
                        .access(receiver)?
                        .ok_or("cannot update a shared receiver")?,
                    _ => self.access(&syn::parse_quote!(&mut #receiver))?.unwrap(),
                };
                let (place, value) = boxed::peel_place(place, value);
                return self.mutate_place(m, &op, usage, place, value);
            }
        }
        let slice = views::slice(receiver);
        if let Some((root, _)) = slice {
            receiver = root;
        }
        let Ok(name) = path(receiver) else {
            return self.projected_update(m, receiver, usage);
        };
        let Some(&(index, mutable)) = self.names.get(&name) else {
            return Ok(None);
        };
        let ty = self.locals[index as usize].clone();
        let method = m.method.to_string();
        let op = method.as_str();
        if !updates(&ty, op)
            || (self.defs.contracts.is_empty()
                && !matches!(
                    ty,
                    Ty::Option(_)
                        | Ty::LocalOption(_)
                        | Ty::Array(..)
                        | Ty::Slice(..)
                        | Ty::HeapVec(_)
                        | Ty::HeapDeque(_)
                        | Ty::HeapList(_)
                        | Ty::BinaryHeap(_)
                        | Ty::HeapMap(..)
                        | Ty::HeapSet(_)
                        | Ty::U8
                        | Ty::Text(_)
                        | Ty::OwnedText
                        | Ty::Char
                ))
        {
            return Ok(None);
        }
        if let Some((_, exclusive)) = slice {
            if !exclusive || ty.sequence().is_none() {
                return Err("write through a mutable array slice".into());
            }
            if matches!(ty, Ty::HeapVec(_)) && !updates(&Ty::Slice(Box::new(Ty::U32), 0), op) {
                return Err("a slice cannot resize its backing vector".into());
            }
        }
        self.available(index)?;
        if !mutable {
            return Err(format!(
                "{name}.{op} needs a mutable local. Use let mut {name}"
            ));
        }
        let mut out = self.update_binding(m, index, op, usage)?;
        self.write_back(index, &mut out.code);
        Ok(Some(out))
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
        if matches!(ty, Ty::Vec(_) | Ty::Map(..)) && self.undecided_slot(index) {
            self.infer_sdk_update(&receiver, m, op)?;
        }
        if ty == Ty::OwnedText {
            return self.update_text(index, m);
        }
        if let Ty::Option(item) | Ty::LocalOption(item) = &ty {
            return self.option_update(index, m, item);
        }
        if matches!(ty, Ty::HeapMap(..) | Ty::HeapSet(_)) {
            return self.tree_update(index, m, usage);
        }
        if let Ty::BinaryHeap(t) = &ty {
            return self.priority_update(index, t, m);
        }
        if let Ty::HeapList(t) = &ty {
            return self.list_update(index, t, m);
        }
        if let Ty::HeapDeque(t) = &ty {
            return self.deque_update(index, t, m);
        }
        if let Ty::HeapVec(t) = &ty {
            if let Some(mut value) = self.heap_update(index, t, receiver.clone(), m)? {
                if matches!(
                    op,
                    "extend" | "append" | "extend_from_slice" | "extend_from_within"
                ) {
                    self.grow_capacity(index, &mut value.code)?;
                }
                return Ok(value);
            }
        }
        if op == "extend" && matches!(ty, Ty::Vec(_)) {
            count(op, m.args.len(), 1)?;
            return self.sdk_collect(
                Some(index),
                Some(&ty),
                &m.args[0],
                expr::loop_bound(&m.attrs)?,
            );
        }
        if ty.sequence().is_some() {
            return self.array_mutate(receiver, index, m);
        }
        if matches!(ty, Ty::Text(_)) {
            return self.text_case(index, m);
        }
        if matches!(ty, Ty::U8 | Ty::Char) {
            count(op, m.args.len(), 0)?;
            let name = op.replacen("make_", "to_", 1);
            let mut code = self.method(receiver, &name, vec![], None)?.code;
            code.push(Step::Set(index));
            code.extend(Expr::void().code);
            return Ok(Expr { ty: Ty::Void, code });
        }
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
                code.extend(outcomes::present(&saved).code);
                code.push(Step::If(update, saved.code));
            }
            return Ok(Expr { ty: saved.ty, code });
        }
        let mut code = if op.starts_with("insert_from_") || op == "copy_from_slice" {
            self.splice(receiver, m)?
        } else if op == "extend_from_slice" && matches!(ty, Ty::Vec(_)) {
            count(op, m.args.len(), 1)?;
            let values = self
                .sdk_push_slice(&m.args[0], Some(&ty), Some(index))?
                .expect(&ty)?;
            if assignment::writes_local(&values.code, index) {
                return Err(
                    "cannot overwrite the destination while preparing its extension".into(),
                );
            }
            values.code
        } else if op.starts_with("extend_from_") {
            count(op, m.args.len(), 1)?;
            if ty == Ty::Bytes {
                self.extend_bytes(receiver, &m.args[0])?
            } else {
                let suffix = self
                    .array_literal("vec", &m.args[0], Some(&ty))?
                    .expect(&ty)?;
                calls::host_expr("vec_append", vec![receiver, suffix], ty).code
            }
        } else if op == "remove" {
            // Preserve the Option<()> discriminant even when removal and
            // inspection are separate statements. A missing key is a no-op.
            count(op, m.args.len(), 1)?;
            let mut prefix = vec![];
            let t = match &ty {
                Ty::Map(k, _) => &**k,
                _ => &Ty::U32,
            };
            let arg = self.collection_arg(&m.args[0], t)?;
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
            let flag = self.save(present, &mut prefix);
            prefix.extend(expr::branch(flag.clone(), updated, receiver)?.code);
            prefix.push(Step::Set(index));
            let value = match usage {
                Use::Presence(want_present) => {
                    self.arithmetic("==", flag, Expr::literal(Ty::Bool, u8::from(want_present)))?
                }
                Use::Statement => Expr::void(),
                Use::Value => Expr::call(
                    Op::Pack(vec![]),
                    vec![flag, Expr::void()],
                    Ty::Void.optional(),
                ),
            };
            return Ok(pattern::append(prefix, value));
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

impl Scope<'_> {
    pub(super) fn option_update(
        &mut self,
        slot: u32,
        m: &syn::ExprMethodCall,
        item: &Ty,
    ) -> Res<Expr> {
        let id = m.method.to_string();
        let receiver = self.get(slot);
        let ty = receiver.ty.clone();
        let some = |v| outcomes::wrap(v, &ty);
        let none = || outcomes::absent(None, &ty);
        let present = || outcomes::present(&receiver);
        let get = || outcomes::get(&receiver, item);
        let args: Vec<_> = m.args.iter().collect();
        let mut code = vec![];
        let out = match (id.as_str(), args.as_slice()) {
            ("take", []) | ("replace", [_]) => {
                let next = if let Some(arg) = args.first() {
                    let v = self.expr(arg, Some(item))?;
                    some(self.save(v, &mut code))
                } else {
                    none()
                };
                let old = self.save(receiver.clone(), &mut code);
                code.extend(next.code);
                code.push(Step::Set(slot));
                old
            }
            ("take_if", [f]) => {
                // The predicate can update the item on either outcome.
                // On success take the *new* value, on failure retain it.
                let test = self.mutable_callback(
                    f,
                    get(),
                    borrows::Place::success(slot),
                    Some(&Ty::Bool),
                )?;
                let mut take = vec![];
                let updated = self.save(receiver.clone(), &mut take);
                take.extend(none().code);
                take.push(Step::Set(slot));
                expr::select(
                    present(),
                    expr::select(test, pattern::append(take, updated), none()),
                    none(),
                )
            }
            ("insert", [_])
            | ("get_or_insert", [_])
            | ("get_or_insert_with", [_])
            | ("get_or_insert_default", []) => {
                let fill = match id.as_str() {
                    "get_or_insert_with" => {
                        self.loaned.insert(slot);
                        let value = self.callback(args[0], vec![], false, Some(item))?;
                        self.loaned.remove(&slot);
                        value
                    }
                    "get_or_insert_default" => self.defs.default_value(item)?,
                    _ => {
                        let v = self.expr(args[0], Some(item))?;
                        self.save(v, &mut code)
                    }
                };
                let new = some(fill);
                let updated = if id == "insert" {
                    new
                } else {
                    expr::select(present(), receiver.clone(), new)
                };
                code.extend(updated.code);
                code.push(Step::Set(slot));
                get()
            }
            _ => return Err(format!("invalid arguments for Option::{id}")),
        };
        Ok(pattern::append(code, out))
    }

    pub(super) fn mem_call(&mut self, id: &str, args: &[&E]) -> Res<Expr> {
        if self.spec {
            return Err("memory updates belong in the contract body".into());
        }
        if !matches!(id, "replace" | "take" | "swap") {
            return Err(format!("unsupported mem operation {id}"));
        }
        count(id, args.len(), if id == "take" { 1 } else { 2 })?;
        let (dst, old) = self.mutable_place(args[0])?;
        let slot = dst.slot;
        let mut code = vec![];
        let snapshot = self.save_position(old.clone(), &mut code);
        let saved = self.get(snapshot);
        self.snapshot_capacity(slot, snapshot, &mut code);
        let mut capacity = None;
        let next = match id {
            "swap" => {
                let (other, v) = self.mutable_place(args[1])?;
                if v.ty != old.ty {
                    return Err("swap requires two locals of the same type".into());
                }
                let v = self.save(v, &mut code);
                if slot == other.slot {
                    let (a, b) = dst
                        .fields(&other)
                        .ok_or("swap requires two distinct mutable locals or fields")?;
                    let record = self.replace_members(self.get(slot), &[(a, v), (b, saved)]);
                    code.extend(record.code);
                    code.push(Step::Set(slot));
                    self.write_back(slot, &mut code);
                    return Ok(pattern::append(code, Expr::void()));
                }
                self.swap_capacity(slot, other.slot, snapshot, &mut code)?;
                other.store(self, saved.clone(), &mut code);
                v
            }
            "take" => match &old.ty {
                Ty::HeapVec(t) | Ty::HeapDeque(t) | Ty::BinaryHeap(t) => {
                    self.take_capacity(slot, t, &mut code)?;
                    self.defs.default_value(&old.ty)?
                }
                ty => self.defs.default_value(ty)?,
            },
            _ => {
                self.loaned.insert(slot);
                let v = self.expr(args[1], Some(&old.ty))?;
                self.loaned.remove(&slot);
                capacity = self.replace_capacity(slot, args[1], &v)?;
                v
            }
        };
        dst.store(self, next, &mut code);
        if let Some((id, cap)) = capacity {
            slices::assign(&mut code, id, cap);
        }
        Ok(pattern::append(
            code,
            if id == "swap" { Expr::void() } else { saved },
        ))
    }
}
