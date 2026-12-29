//! Preserve byte-array length at the SDK boundary. A fixed array held in
//! a local uses BytesN internally, so copying doesn't expose linear memory.
use super::*;
use calls::host_expr;

// A literal, possibly retyped as a Rust slice or widened from BytesN,
// can feed bytes_copy_from_linear_memory without allocating a suffix.
fn static_bytes(source: &Expr) -> Option<&[u8]> {
    let [Step::Call(Call {
        op: Op::Data(data), ..
    }), views @ ..] = source.code.as_slice()
    else {
        return None;
    };
    views
        .iter()
        .all(|step| {
            matches!(
                step,
                Step::Call(Call {
                    op: Op::Representation,
                    ..
                }) | Step::Call(Call {
                    op: Op::Convert,
                    ret: Ty::Bytes,
                    ..
                })
            )
        })
        .then_some(data.as_slice())
}

impl Scope<'_> {
    // The host carries one byte in a U32Val. Rust uses a u8, including
    // for an inferred local, an iterator item, and the inner type of get.
    // Proof expressions retain their existing full-word numeric syntax.
    pub(super) fn byte_item_type(&self) -> Ty {
        if self.spec || self.defs.contracts.is_empty() {
            Ty::U32
        } else {
            Ty::U8
        }
    }

    pub(super) fn byte_item(&self, word: Expr) -> Expr {
        if self.byte_item_type() == Ty::U8 {
            Expr::call(Op::IntCast, vec![word], Ty::U8)
        } else {
            word
        }
    }

    pub(super) fn fresh_bytes(value: Expr) -> Expr {
        // A new byte literal, pack or window already allocated the one
        // requested object. A named window can be reused, in which case
        // a constructor must use its live length, not its capacity.
        let last = value.code.iter().rev().find(|s| {
            !matches!(
                s,
                Step::Call(Call {
                    op: Op::Representation,
                    ..
                })
            )
        });
        if matches!(
            last,
            Some(Step::Call(Call {
                op: Op::Data(_) | Op::Pack(_),
                ..
            }))
        ) || matches!(last, Some(Step::Call(Call {op: Op::Host(id), ..})) if id == "bytes_slice")
        {
            return value;
        }
        let ty = value.ty.clone();
        Expr::call(Op::FreshBytes, vec![value], ty)
    }

    pub(super) fn extend_bytes(&mut self, input: Expr, arg: &E) -> Res<Code> {
        let source = self.array_literal("bytes", arg, Some(&Ty::Bytes))?;
        if let Some(data) = static_bytes(&source) {
            // input is the already evaluated receiver slot. SDK 30.1
            // writes exactly at self.len(), including an empty extension.
            let index = host_expr("bytes_len", vec![input.clone()], Ty::U32);
            return Ok(
                Expr::call(Op::CopyBytes(data.to_vec()), vec![input, index], Ty::Bytes).code,
            );
        }
        // A borrowed array or slice already holds one BytesObject. The
        // host append copies exactly its live contents into a fresh object.
        Ok(host_expr("bytes_append", vec![input, source], Ty::Bytes).code)
    }

    // Parse the digits, not only their numeric value. The SDK preserves
    // leading zeros and supports literals longer than a primitive integer.
    pub(super) fn sdk_bytes(&mut self, name: &str, args: &[&E]) -> Res<Expr> {
        let bytes = match args {
            [] if name == "bytes" => Vec::new(),
            [array @ E::Array(_)] => return self.array_literal(name, array, None),
            [E::Lit(syn::ExprLit {
                lit: syn::Lit::Int(n),
                ..
            })] if n.suffix().is_empty() => {
                let text = n.to_string().replace('_', "");
                let (radix, width, digits) = if let Some(rest) = text.strip_prefix("0x") {
                    (16, 2, rest)
                } else if let Some(rest) = text.strip_prefix("0b") {
                    (2, 8, rest)
                } else {
                    return Err("byte literals need 0x or 0b, or use an array".into());
                };
                if digits.len() > 65536 * width {
                    return Err("byte literal exceeds 65536 bytes".into());
                }
                digits
                    .as_bytes()
                    .rchunks(width)
                    .rev()
                    .map(|chunk| {
                        // syn has already validated the radix and digits.
                        u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), radix).unwrap()
                    })
                    .collect()
            }
            _ => {
                return Err(format!(
                    "use {name}!(&env, [1, 2]) or {name}!(&env, 0x0102)"
                ))
            }
        };
        let ty = if name == "bytes" {
            Ty::Bytes
        } else {
            Ty::BytesN(bytes.len() as u32)
        };
        Ok(Expr::call(Op::Data(bytes), vec![], ty))
    }

    pub(super) fn splice(&mut self, input: Expr, m: &syn::ExprMethodCall) -> Res<Code> {
        count(&m.method.to_string(), m.args.len(), 2)?;
        let index = self.expr(&m.args[0], Some(&Ty::U32))?;
        if m.method == "copy_from_slice" {
            let arg = &m.args[1];
            let (inner, shared) = events::operand(arg);
            // Preserve the literal fast path, including tables larger
            // than the fixed computed-array bound.
            let source = if shared
                && matches!(inner, E::Array(a) if a.elems.iter().all(arrays::byte_literal))
            {
                self.array_literal("bytesn", inner, None)?
            } else {
                self.native_slice(arg, Ty::U8)?
            };
            if let Some(data) = static_bytes(&source) {
                return Ok(
                    Expr::call(Op::CopyBytes(data.to_vec()), vec![input, index], Ty::Bytes).code,
                );
            }
            return Ok(Expr::call(
                Op::CopySlice,
                vec![input, index, source.array_view(Ty::Bytes)],
                Ty::Bytes,
            )
            .code);
        }
        let bytes = if m.method == "insert_from_bytes" {
            self.expr(&m.args[1], Some(&Ty::Bytes))?
        } else {
            self.array_literal("bytes", &m.args[1], None)?
        };
        let mut code = vec![];
        let i = self.save(index, &mut code);
        let data = self.save(bytes, &mut code);
        let len = host_expr("bytes_len", vec![input.clone()], Ty::U32);
        let left = host_expr(
            "bytes_slice",
            vec![input.clone(), Expr::literal(Ty::U32, 0), i.clone()],
            Ty::Bytes,
        );
        let right = host_expr("bytes_slice", vec![input, i, len], Ty::Bytes);
        let first = host_expr("bytes_append", vec![left, data], Ty::Bytes);
        code.extend(host_expr("bytes_append", vec![first, right], Ty::Bytes).code);
        Ok(code)
    }

    pub(super) fn fixed_buffer(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("to_buffer", m.args.len(), 0)?;
        let Some(syn::GenericArgument::Const(bound)) = m
            .turbofish
            .as_ref()
            .filter(|p| p.args.len() == 1)
            .and_then(|p| p.args.first())
        else {
            return Err("provide a fixed buffer size with to_buffer::<N>()".into());
        };
        let value = self.expr(&m.receiver, None)?;
        if value.ty != Ty::Bytes {
            return Err("to_buffer requires SDK Bytes".into());
        }
        let capacity = unsigned(bound)?;
        let mut code = vec![];
        let saved = self.save(value, &mut code);
        let len = host_expr("bytes_len", vec![saved.clone()], Ty::U32);
        let fits = self.arithmetic("<=", len, Expr::literal(Ty::U32, capacity))?;
        code.extend(Expr::call(Op::Assert, vec![fits], Ty::Void).code);
        code.push(Step::Drop);
        code.extend(saved.code);
        Ok(Expr {
            ty: Ty::Bytes,
            code,
        }
        .array_view(Ty::BytesBuffer(capacity)))
    }

    pub(super) fn copy_into_slice(&mut self, m: &syn::ExprMethodCall) -> Res<Expr> {
        count("copy_into_slice", m.args.len(), 1)?;
        if self.spec {
            return Err("copy_into_slice belongs in the function body".into());
        }
        let mut input = self.expr(&m.receiver, None)?;
        if input.ty == Ty::String {
            input = host_expr("string_to_bytes", vec![input], Ty::Bytes);
        }
        let mut code = vec![];
        let value = self.save(input.expect(&Ty::Bytes)?, &mut code);
        let arg = borrows::strip(&m.args[0]);
        let (place, destination) = match arg {
            E::Reference(r) if r.mutability.is_some() => {
                if let Ok(name) = path(borrows::strip(&r.expr)) {
                    if !matches!(self.names.get(&name), Some((_, true))) {
                        return Err(format!("use let mut {name} for the destination"));
                    }
                }
                self.mutable_place(arg)?
            }
            E::Path(_)
                if path(arg)
                    .ok()
                    .and_then(|n| self.names.get(&n))
                    .is_some_and(|(slot, _)| self.aliases.contains_key(slot)) =>
            {
                self.mutable_place(arg)?
            }
            _ => self
                .access(arg)?
                .ok_or("copy_into_slice expects &mut array or an exclusive byte slice")?,
        };
        let destination = self.save(destination, &mut code);
        let replacement = match destination.ty {
            Ty::BytesN(n) => Expr::call(Op::Convert, vec![value], Ty::BytesN(n)),
            Ty::Array(ref element, n) if **element == Ty::U8 => {
                Expr::call(Op::Convert, vec![value], Ty::BytesN(n)).array_view(destination.ty)
            }
            Ty::Slice(ref element, _) | Ty::HeapVec(ref element) if **element == Ty::U8 => {
                // An exclusive window has a runtime length. Check it before
                // replacing the window, and preserve both neighboring parts.
                let len = host_expr("bytes_len", vec![value.clone()], Ty::U32);
                slices::require(
                    &mut code,
                    slices::compare("==", len, arrays::len(&destination)),
                );
                value.array_view(destination.ty)
            }
            _ => {
                return Err("copy_into_slice needs a fixed-size byte array or a byte slice".into())
            }
        };
        place.store(self, replacement, &mut code);
        Ok(pattern::append(code, Expr::void()))
    }
}

impl Scope<'_> {
    // TryFrom<Bytes> uses ConversionError, unlike TryFromVal for a
    // Rust array. Check the length once before treating the handle as
    // a fixed buffer. A failed conversion must not trap on the payload.
    pub(super) fn bytes_conversion(&mut self, req: conversions::Request<'_>) -> Res<Expr> {
        let input = self.expr(req.arg, None)?;
        let hash = self.is_digest(&input);
        if let Some(source) = req.source {
            if input.ty != source {
                return Err(format!("expected {source:?}, got {:?}", input.ty));
            }
            if req.source_hash != hash {
                return Err(
                    "the declared Hash<32> or BytesN<32> source does not match this value".into(),
                );
            }
        }
        let target = req.target;
        if hash || matches!(input.ty, Ty::Curve(_)) {
            // Only the byte-backed wrappers expose these conversions.
            // Their array implementation is Into, not From. TryFrom still
            // applies through the standard library blanket impl for Into.
            let wire = match &input.ty {
                Ty::Curve(kind) => kind.wire(),
                ty => ty.clone(),
            };
            if !matches!(wire, Ty::BytesN(_))
                || req.borrowed
                || self.reference_depth(req.arg) != 0
                || target == Ty::String
            {
                return Err(format!(
                    "no owned byte conversion from {} to {target:?}",
                    if hash {
                        "Hash<32>".into()
                    } else {
                        analysis::spelling(&input.ty)
                    }
                ));
            }
            if matches!(target, Ty::Array(..)) && req.from && !req.fallible {
                return Err("use .into() for an SDK wrapper's fixed byte array".into());
            }
            let bytes = if let Ty::Curve(kind) = input.ty {
                self.wrapper_method(kind, input, "into_bytes", vec![])?
            } else {
                Self::hash_bytes(input)
            };
            let target = if matches!(target, Ty::Named(_)) {
                wire
            } else {
                target
            };
            return Ok(conversions::infallible(
                bytes.expect(&target)?,
                req.fallible,
            ));
        }
        if req.fallible {
            let width = match (&input.ty, &target) {
                (Ty::Bytes, Ty::BytesN(n) | Ty::Array(_, n)) => *n,
                _ => return Err("use TryFrom<Bytes> for BytesN<N> or [u8; N]".into()),
            };
            let mut code = vec![];
            let value = self.save(input, &mut code);
            let length = host_expr("bytes_len", vec![value.clone()], Ty::U32);
            let valid = slices::compare("==", length, slices::num(width));
            let local = Ty::LocalResult(
                Box::new(target.clone()),
                Box::new(conversions::CONVERSION_ERROR),
            );
            let converted = value.array_view(target);
            let ok = outcomes::wrap(converted, &local);
            let err = outcomes::absent(None, &local);
            return Ok(pattern::append(code, expr::select(valid, ok, err)));
        }
        match (&input.ty, &target) {
            (Ty::BytesN(_), Ty::Array(..) | Ty::Bytes) => input.expect(&target),
            (Ty::String, Ty::Bytes) => Ok(host_expr("string_to_bytes", vec![input], target)),
            (Ty::Bytes, Ty::String) => Ok(host_expr("bytes_to_string", vec![input], target)),
            (source, dest) if source == dest => Ok(input),
            (Ty::Bytes, Ty::BytesN(_) | Ty::Array(..)) => {
                Err("a fixed width needs try_from or try_into".into())
            }
            _ => Err(format!(
                "no byte conversion from {:?} to {target:?}",
                input.ty
            )),
        }
    }
}
