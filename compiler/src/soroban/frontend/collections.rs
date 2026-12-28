//! Lower SDK array constructors, collection literals and range expressions.
//! A range receiver is evaluated once, before its start and end bounds.
use super::*;
use calls::host_expr;
mod extend;
mod slice;
mod sparse;
mod user;
pub(super) use slice::SliceBounds;

// from_array creates one vector after encoding every item. from_slice
// and Extend push after each conversion. A private converter can observe
// the host object order or perform other effects between those pushes.
pub(super) struct Push {
    pub(super) destination: Option<u32>,
    pub(super) limit: Option<u32>,
}

impl Scope<'_> {
    pub(super) fn array_literal(&mut self, kind: &str, arg: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.array_input(kind, arg, hint, false)
    }

    // SDK byte constructors copy Rust slices. Other consumers of the
    // same argument (append, arithmetic and SDK object views) do not.
    pub(super) fn array_input(
        &mut self,
        kind: &str,
        arg: &E,
        hint: Option<&Ty>,
        constructor: bool,
    ) -> Res<Expr> {
        let array = match arg {
            E::Reference(r) if r.mutability.is_none() => &*r.expr,
            a => a,
        };
        let bytes = matches!(kind, "bytes" | "bytesn");
        let value = match array {
            E::Array(a) if bytes && !a.elems.iter().all(arrays::byte_literal) => {
                let n = a.elems.len() as u32;
                let t = Ty::BytesN(n);
                self.expr(array, Some(&t))?
            }
            E::Array(a) if kind != "map" || a.elems.iter().all(|e| matches!(e, E::Tuple(_))) => {
                self.collection(kind, a.elems.iter().collect(), hint)?
            }
            E::Repeat(r) if bytes && arrays::byte_literal(&r.expr) => arrays::byte_repeat(r)?,
            E::Repeat(r) if bytes => self.expr(array, Some(&Ty::BytesN(unsigned(&r.len)?)))?,
            E::Repeat(r) if kind == "vec" => self.vector_repeat(r, hint, None)?,
            _ if bytes => {
                let v = self.expr(array, None)?;
                let v = if matches!(v.ty.sequence(), Some((Ty::U8, _))) {
                    let v = if constructor && !self.defs.contracts.is_empty() {
                        Self::fresh_bytes(v)
                    } else {
                        v
                    };
                    arrays::view(v)
                } else {
                    v
                };
                if !(matches!(v.ty, Ty::BytesN(_)) || kind == "bytes" && v.ty == Ty::Bytes) {
                    return Err("expected a fixed-size byte array".into());
                }
                v
            }
            _ => {
                // Named arrays already carry their local type. In a
                // repeated literal, use the constructor to infer nested
                // variants before evaluating the initializer exactly once.
                let hint = match (array, hint) {
                    (E::Repeat(r), Some(Ty::Map(k, v))) if kind == "map" => Some(Ty::Array(
                        Box::new(Ty::Tuple(vec![
                            self.collection_hint(k),
                            self.collection_hint(v),
                        ])),
                        unsigned(&r.len)?,
                    )),
                    _ => None,
                };
                let value = self.expr(array, hint.as_ref())?;
                if kind == "vec" {
                    self.sdk_array_values(value, None)?
                } else {
                    self.map_from_array(value)?
                }
            }
        };
        if kind == "bytes" {
            value.expect(&Ty::Bytes)
        } else {
            Ok(value)
        }
    }

    // Only the SDK methods taking &[T] can coerce a borrowed alloc Vec.
    // Leave array literals on the constructor path for element inference.
    pub(super) fn sdk_vec_slice(&mut self, arg: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.sdk_push_slice(arg, hint, None)
    }

    pub(super) fn sdk_push_slice(
        &mut self,
        arg: &E,
        hint: Option<&Ty>,
        destination: Option<u32>,
    ) -> Res<Expr> {
        let arg = borrows::strip(arg);
        let push = Some(Push {
            destination,
            limit: None,
        });
        let value = match events::operand(arg).0 {
            E::Array(a) => return self.vector_literal(a.elems.iter().collect(), hint, push),
            E::Repeat(r) => return self.vector_repeat(r, hint, push),
            _ => self.borrowed_items(arg)?,
        };
        self.sdk_array_values(value, push)
    }

    fn borrowed_items(&mut self, arg: &E) -> Res<Expr> {
        let mutable = matches!(arg, E::Reference(r) if r.mutability.is_some());
        let value = if mutable {
            self.mutable_place(arg)?.1
        } else {
            self.expr(arg, None)?
        };
        // The borrowed view has the current length. Evaluate its source
        // once and retain the normal per-item serialization checks.
        if let Ty::HeapVec(t) = &value.ty {
            if !mutable && self.reference_depth(arg) == 0 {
                return Err("expected a fixed array or borrowed slice for Vec".into());
            }
            let slice = Ty::Slice(t.clone(), u32::MAX);
            Ok(value.array_view(slice))
        } else {
            Ok(value)
        }
    }

    // SDK collections store serialized words even for an inferred type.
    // Follow the same supported carriers as IntoVal. A local Rust tuple
    // also serializes each field, without losing the tuple's element types.
    pub(super) fn sdk_item_type(&self, ty: &Ty) -> Ty {
        if self.defs.contracts.is_empty() {
            return ty.clone();
        }
        self.wire_shape(ty).unwrap_or_else(|| ty.clone())
    }

    // A slice's static length is an upper bound. Keep the actual
    // length separate, evaluate its source once and visit only live
    // elements. Each conversion happens before its own SDK insertion.
    fn sdk_slice_values(&mut self, value: Expr, target: Ty, cap: u32, seed: Expr) -> Res<Expr> {
        let ty = seed.ty.clone();
        let mut code = vec![];
        let view = self.save(value, &mut code);
        let count = self.save(arrays::len(&view), &mut code);
        let index = self.locals.len() as u32;
        let i = self.save(Expr::literal(Ty::U32, 0), &mut code);
        let output = self.locals.len() as u32;
        let result = self.save(seed, &mut code);
        let test = self.arithmetic("<", i.clone(), count)?;
        let item = arrays::item(view, i.clone());
        let word = self.collection_word(item, &target)?;
        let mut body = host_expr("vec_push_back", vec![result.clone(), word], ty.clone()).code;
        body.push(Step::Set(output));
        body.extend(self.arithmetic("+", i, Expr::literal(Ty::U32, 1))?.code);
        body.push(Step::Set(index));
        body.extend(Expr::void().code);
        code.extend(expr::bounded_scan(test.code, body, cap)?);
        code.push(Step::Drop);
        Ok(pattern::append(code, result))
    }

    // A private array can already carry SDK words. If they need no
    // conversion, a push loop can consume the snapshot without unrolling.
    pub(super) fn sdk_array_values(&mut self, value: Expr, push: Option<Push>) -> Res<Expr> {
        let Some((source, n)) = value.ty.sequence() else {
            return Err("expected an array literal or a fixed array for Vec".into());
        };
        // Growable Rust buffers have a private layout. Even a matching
        // item type cannot make the buffer itself an SDK vector.
        if !matches!(value.ty, Ty::Array(..) | Ty::Slice(..)) {
            return Err("expected a fixed array or borrowed slice for Vec".into());
        }
        let target = self.collection_type(source);
        self.defs.collection_encoder(&target)?;
        if *source == target && !self.defs.guest_item(source) {
            match &push {
                None => {
                    // The ordinary representation is already a VecObject.
                    // A second SDK from_array on the same Copy array must
                    // nevertheless produce a distinct object. Keep the
                    // private array type up to the usual SDK view.
                    let value =
                        if !self.defs.contracts.is_empty() && matches!(value.ty, Ty::Array(..)) {
                            let ty = value.ty.clone();
                            Expr::call(Op::FreshVector, vec![value], ty)
                        } else {
                            value
                        };
                    return Ok(arrays::view(value));
                }
                Some(p) if p.limit.is_none_or(|limit| n <= limit) => {
                    let mut code = vec![];
                    let view = self.save(arrays::view(value), &mut code);
                    let seed = self.vector_seed(&view.ty, p.destination)?;
                    let ty = view.ty.clone();
                    let result = Expr::call(Op::ExtendSlice, vec![seed, view], ty);
                    return Ok(pattern::append(code, result));
                }
                // A short explicit bound only permits a prefix. Emit
                // those pushes before sdk_collect traps at the bound.
                _ => {}
            }
        }
        if matches!(value.ty, Ty::Slice(..)) {
            let ty = Ty::Vec(Box::new(target.clone()));
            let seed = self.vector_seed(&ty, push.and_then(|p| p.destination))?;
            return self.sdk_slice_values(value, target, n, seed);
        }
        arrays::bounded(n)?;
        let mut code = vec![];
        let array = self.save(value, &mut code);
        let mut words = vec![];
        for i in 0..n {
            let item = arrays::item(array.clone(), Expr::literal(Ty::U32, i));
            words.push(self.collection_word(item, &target)?);
        }
        let vector = self.vector_words(target, words, push)?;
        Ok(pattern::append(code, vector))
    }

    fn vector_seed(&self, ty: &Ty, destination: Option<u32>) -> Res<Expr> {
        match destination {
            Some(slot) => self.get(slot).expect(ty),
            None => Ok(host_expr("vec_new", vec![], ty.clone())),
        }
    }

    fn vector_words(&self, target: Ty, words: Vec<Expr>, push: Option<Push>) -> Res<Expr> {
        let ty = Ty::Vec(Box::new(target));
        let Some(push) = push else {
            return Ok(Expr::call(Op::Pack(vec![]), words, ty));
        };
        let mut vector = self.vector_seed(&ty, push.destination)?;
        // sdk_collect emits the final bound guard. All array operands
        // ran first, but conversions beyond the bound must never run.
        for word in words
            .into_iter()
            .take(push.limit.unwrap_or(u32::MAX) as usize)
        {
            vector = host_expr("vec_push_back", vec![vector, word], ty.clone());
        }
        Ok(vector)
    }

    fn map_argument(&mut self, value: Expr, code: &mut Code) -> Expr {
        // Only these direct literals need no snapshot. Object-producing
        // constants can change handle order and later entries can mutate
        // even a bare local read.
        if matches!(
            value.code.as_slice(),
            [Step::Call(Call {
                op: Op::Literal(_),
                ret: Ty::Bool | Ty::U32 | Ty::I32 | Ty::Void,
                ..
            })]
        ) {
            value
        } else {
            self.save(value, code)
        }
    }

    fn sdk_map(&mut self, types: (Ty, Ty), entries: Vec<(Expr, Expr)>) -> Res<Expr> {
        let k = self.collection_type(&types.0);
        let v = self.collection_type(&types.1);
        let ty = Ty::Map(Box::new(k.clone()), Box::new(v.clone()));
        if !self.defs.contracts.is_empty() {
            self.defs.collection_safe(&ty)?;
        }
        let mut map = host_expr("map_new", vec![], ty.clone());
        for (key, value) in entries {
            let key = self.collection_word(key, &k)?;
            let value = self.collection_word(value, &v)?;
            map = host_expr("map_put", vec![map, key, value], ty.clone());
        }
        Ok(map)
    }

    // Evaluate an array expression just once before the first map update.
    // Map::from_array retains the last value of each duplicate key.
    fn map_from_array(&mut self, value: Expr) -> Res<Expr> {
        let Some((Ty::Tuple(fields), n)) = value.ty.array() else {
            return Err("Map::from_array expects an array of (key, value) entries".into());
        };
        count("map entry", fields.len(), 2)?;
        let types = (fields[0].clone(), fields[1].clone());
        arrays::bounded(n)?;
        let mut code = vec![];
        let array = self.save(value, &mut code);
        let mut entries = vec![];
        for i in 0..n {
            let item = self.save(
                arrays::item(array.clone(), Expr::literal(Ty::U32, i)),
                &mut code,
            );
            let k = self.project(item.clone(), "0".into())?;
            let v = self.project(item, "1".into())?;
            entries.push((k, v));
        }
        let map = self.sdk_map(types, entries)?;
        self.defs.collection_safe(&map.ty)?;
        Ok(pattern::append(code, map))
    }

    pub(super) fn collection(&mut self, name: &str, args: Args, hint: Option<&Ty>) -> Res<Expr> {
        match name {
            "bytes" | "bytesn" => {
                let data = args
                    .iter()
                    .map(|e| {
                        u8::try_from(unsigned(e)?).map_err(|_| "byte must be in 0..=255".to_owned())
                    })
                    .collect::<Res<Vec<u8>>>()?;
                Ok(Expr::call(
                    Op::Data(data.clone()),
                    vec![],
                    Ty::BytesN(data.len() as u32),
                ))
            }
            "map" => {
                let mut types = match hint {
                    Some(Ty::Map(k, v)) => Some((*k.clone(), *v.clone())),
                    _ => None,
                };
                // map! passes the complete array into Map::from_array.
                // Snapshot keys and values in source order before map_new
                // and the first map_put, including reads of mutable locals.
                let mut code = vec![];
                let mut entries = vec![];
                for entry in args {
                    let E::Tuple(pair) = entry else {
                        return Err("map! expects (key, value) entries".into());
                    };
                    count("map! entry", pair.elems.len(), 2)?;
                    let k = types.as_ref().map(|(k, _)| self.collection_hint(k));
                    let v = types.as_ref().map(|(_, v)| self.collection_hint(v));
                    let key = self.expr(&pair.elems[0], k.as_ref())?;
                    let val = self.expr(&pair.elems[1], v.as_ref())?;
                    types.get_or_insert_with(|| (key.ty.clone(), val.ty.clone()));
                    entries.push((
                        self.map_argument(key, &mut code),
                        self.map_argument(val, &mut code),
                    ));
                }
                let map = self.sdk_map(types.unwrap_or((Ty::Val, Ty::Val)), entries)?;
                Ok(pattern::append(code, map))
            }
            _ => self.vector_literal(args, hint, None),
        }
    }

    pub(super) fn vector_literal(
        &mut self,
        args: Args,
        hint: Option<&Ty>,
        push: Option<Push>,
    ) -> Res<Expr> {
        let mut items = vec![];
        let mut elem = match hint {
            Some(Ty::Vec(t)) => Some(*t.clone()),
            _ => None,
        };
        for e in args {
            let hint = elem.as_ref().map(|t| self.collection_hint(t));
            let v = self.expr(e, hint.as_ref())?;
            elem = Some(v.ty.clone());
            items.push(v);
        }
        let source = elem.unwrap_or(Ty::Val);
        let target = self.collection_type(&source);
        if !self.defs.contracts.is_empty() {
            self.defs.collection_encoder(&target)?;
        }
        let mut code = vec![];
        if push.is_some() || target != source || self.defs.guest_item(&target) {
            // Complete all array expressions before serializing
            // any of them, just as SDK Vec::from_array does.
            items = items
                .into_iter()
                .map(|item| {
                    let value = self.save(item, &mut code);
                    self.collection_word(value, &target)
                })
                .collect::<Res<_>>()?;
        }
        let vector = self.vector_words(target, items, push)?;
        Ok(pattern::append(code, vector))
    }

    pub(super) fn concat(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("concat", m.args.len(), 0)?;
        let input = self.expr(&m.receiver, None)?;
        if matches!(input.ty, Ty::Array(..) | Ty::Slice(..) | Ty::HeapVec(_)) {
            return self.allocated_slice(input, m);
        }
        let ty = match &input.ty {
            Ty::Vec(t) if matches!(**t, Ty::Vec(_)) => *t.clone(),
            _ => return Err("concat expects a vector of vectors".into()),
        };
        let mut code = vec![];
        let pages = self.save(input, &mut code);
        let n = self.save(
            host_expr("vec_len", vec![pages.clone()], Ty::U32),
            &mut code,
        );
        let index = self.locals.len() as u32;
        let i = self.save(Expr::literal(Ty::U32, 0), &mut code);
        let output = self.locals.len() as u32;
        let collected = self.save(host_expr("vec_new", vec![], ty.clone()), &mut code);
        let test = self.arithmetic("<", i.clone(), n)?;
        let page = host_expr("vec_get", vec![pages, i.clone()], ty.clone());
        let mut body = host_expr("vec_append", vec![collected.clone(), page], ty.clone()).code;
        body.push(Step::Set(output));
        body.extend(self.arithmetic("+", i, Expr::literal(Ty::U32, 1))?.code);
        body.push(Step::Set(index));
        body.extend(Expr::void().code);
        code.extend(expr::bounded(test.code, body, expr::loop_bound(&m.attrs)?)?);
        code.push(Step::Drop);
        code.extend(collected.code);
        Ok(Expr { ty, code })
    }
}
