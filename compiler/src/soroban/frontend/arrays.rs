//! Fixed Rust arrays are local, persistent values. A byte array has the same
//! representation as BytesN, every other array uses a host vector. Length is
//! part of the type and crossing the SDK boundary requires a constructor.
use super::*;
use calls::host_expr;

fn number(n: u32) -> Expr {
    Expr::literal(Ty::U32, n)
}

fn prefixed(mut code: Code, out: Expr) -> Expr {
    code.extend(out.code);
    Expr { ty: out.ty, code }
}

fn size(ty: &Ty) -> (&Ty, u32) {
    ty.sequence_storage().expect("typed array expression")
}

fn representation(t: &Ty, n: u32) -> Ty {
    if *t == Ty::U8 {
        Ty::BytesN(n)
    } else {
        Ty::Vec(Box::new(t.clone()))
    }
}

pub(super) fn view(value: Expr) -> Expr {
    let (t, n) = size(&value.ty);
    let ty = if *t == Ty::U8
        && matches!(
            value.ty,
            Ty::Slice(..) | Ty::HeapVec(_) | Ty::HeapDeque(_) | Ty::HeapList(_) | Ty::BinaryHeap(_)
        ) {
        Ty::Bytes
    } else {
        representation(t, n)
    };
    value.array_view(ty)
}

pub(super) fn item(value: Expr, index: Expr) -> Expr {
    let t = size(&value.ty).0.clone();
    if t == Ty::U8 {
        let byte = host_expr("bytes_get", vec![view(value), index], Ty::U32);
        Expr::call(Op::IntCast, vec![byte], t)
    } else if matches!(value.ty, Ty::Array(..)) {
        // Keep the exact Rust extent at this read. The ordinary adapter
        // already passes the backing vector word unchanged. An explicit
        // Vec::from_array(...).get_unchecked(...) remains an SDK access.
        host_expr("vec_get", vec![value, index], t)
    } else {
        host_expr("vec_get", vec![view(value), index], t)
    }
}

pub(super) fn put(value: Expr, index: Expr, arg: Expr) -> Expr {
    let ret = value.ty.clone();
    let base = view(value);
    let ty = base.ty.clone();
    let new = if arg.ty == Ty::U8 {
        let byte = Expr::call(Op::IntCast, vec![arg], Ty::U32);
        host_expr("bytes_put", vec![base, index, byte], ty)
    } else {
        host_expr("vec_put", vec![base, index, arg], ty)
    };
    Expr::call(Op::Representation, vec![new], ret)
}

// Build a dynamic byte run with one host boundary. Keep large
// constructor arities bounded without re-evaluating any initializer.
fn pack_bytes(items: Vec<Expr>) -> Expr {
    let constant = items
        .iter()
        .map(|item| match &item.code[..] {
            [Step::Call(Call {
                op: Op::Literal(v), ..
            })] => v.parse::<u8>().ok(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>();
    if let Some(bytes) = constant {
        return Expr::call(Op::Data(bytes), vec![], Ty::Bytes);
    }
    let mut items = items.into_iter();
    let chunk = |args| Expr::call(Op::Pack(vec![]), args, Ty::Bytes);
    let mut value = chunk(items.by_ref().take(24).collect());
    while items.len() > 0 {
        let next = chunk(items.by_ref().take(24).collect());
        value = host_expr("bytes_append", vec![value, next], Ty::Bytes);
    }
    value
}

pub(in crate::soroban) fn pack(t: Ty, items: Vec<Expr>) -> Expr {
    let n = items.len() as u32;
    let ty = representation(&t, n);
    let base = if t == Ty::U8 {
        pack_bytes(items)
    } else {
        Expr::call(Op::Pack(vec![]), items, ty)
    };
    Expr::call(Op::Representation, vec![base], Ty::Array(Box::new(t), n))
}

pub(super) fn bounded(n: u32) -> Res<()> {
    if n > 256 {
        return Err("a computed array may contain at most 256 elements".into());
    }
    Ok(())
}

pub(super) fn len(base: &Expr) -> Expr {
    match &base.ty {
        Ty::Slice(t, _)
        | Ty::HeapVec(t)
        | Ty::HeapDeque(t)
        | Ty::HeapList(t)
        | Ty::BinaryHeap(t) => host_expr(
            if **t == Ty::U8 {
                "bytes_len"
            } else {
                "vec_len"
            },
            vec![view(base.clone())],
            Ty::U32,
        ),
        _ => number(size(&base.ty).1),
    }
}

pub(super) fn guard(code: &mut Code, index: &Expr, base: &Expr) {
    slices::require(code, slices::compare("<", index.clone(), len(base)));
}

pub(super) fn byte_literal(e: &E) -> bool {
    matches!(e,E::Lit(syn::ExprLit{lit:syn::Lit::Int(n),..}) if matches!(n.suffix(), "" | "u8"))
}

pub(super) enum Literal<'a> {
    List(&'a syn::ExprArray),
    Repeat(&'a syn::ExprRepeat),
}

pub(super) fn byte_repeat(r: &syn::ExprRepeat) -> Res<Expr> {
    let n = unsigned(&r.len)?;
    if n > 65536 {
        return Err("byte array literal exceeds 65536 bytes".into());
    }
    let b = u8::try_from(unsigned(&r.expr)?).map_err(|_| "byte must be in 0..=255")?;
    Ok(Expr::call(
        Op::Data(vec![b; n as usize]),
        vec![],
        Ty::BytesN(n),
    ))
}

impl Scope<'_> {
    pub(super) fn rust_array(&mut self, e: Literal, hint: Option<&Ty>) -> Res<Expr> {
        let mut t = match hint {
            Some(Ty::Array(t, _)) => Some(*t.clone()),
            Some(Ty::BytesN(_) | Ty::Bytes) => Some(Ty::U8),
            _ => None,
        };
        let mut code = vec![];
        let mut items = vec![];
        match e {
            Literal::List(a) => {
                bounded(a.elems.len() as u32)?;
                // A row bound describes what this compiler can prove
                // about a slice, not part of its Rust element type. Keep
                // the maximum across all rows without replaying effects.
                let infer_rows = t.is_none();
                for arg in &a.elems {
                    if infer_rows && matches!(t, Some(Ty::Text(_) | Ty::Slice(..))) {
                        let row = self.expr(arg, None)?;
                        let prior = t.as_ref().unwrap();
                        t = Some(match (prior, &row.ty) {
                            (Ty::Text(a), Ty::Text(b)) => Ty::Text(*a.max(b)),
                            (Ty::Slice(s, a), Ty::Slice(r, b)) if s == r => {
                                Ty::Slice(s.clone(), *a.max(b))
                            }
                            _ => return Err(format!("expected {prior:?}, got {:?}", row.ty)),
                        });
                        items.push(row);
                    } else {
                        let it = self.expr(arg, t.as_ref())?;
                        t = Some(it.ty.clone());
                        items.push(it);
                    }
                }
                if let Some(target @ (Ty::Text(_) | Ty::Slice(..))) = &t {
                    items = items
                        .into_iter()
                        .map(|v| {
                            if &v.ty == target {
                                v
                            } else {
                                v.array_view(target.clone())
                            }
                        })
                        .collect();
                }
            }
            Literal::Repeat(r) => {
                let n = unsigned(&r.len)?;
                // Preserve compact literal buffers. The SDK and the primitive
                // byte conversions share this same data segment path.
                if byte_literal(&r.expr)
                    && (t == Some(Ty::U8)
                        || matches!(&*r.expr,E::Lit(syn::ExprLit{lit:syn::Lit::Int(v),..}) if v.suffix()=="u8"))
                {
                    let b = byte_repeat(r)?;
                    return b.expect(&Ty::Array(Box::new(Ty::U8), n));
                }
                bounded(n)?;
                let it = self.expr(&r.expr, t.as_ref())?;
                t = Some(it.ty.clone());
                // An expression in [expr; 0] still runs once.
                items = vec![self.save(it, &mut code); n as usize];
            }
        }
        let t = t.ok_or("annotate an empty array with its element type")?;
        // This array is still a Rust value. Validate that the local
        // carrier has a supported SDK encoding, but preserve its tag
        // until an SDK constructor actually serializes the element.
        self.array_item_guard(&t)?;
        Ok(prefixed(code, pack(t, items)))
    }

    pub(super) fn array_method(
        &mut self,
        receiver: Expr,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let (ty, n) = size(&receiver.ty);
        let t = ty.clone();
        let mut code = vec![];
        let base = self.save(receiver, &mut code);
        let out = match (id, args.as_slice()) {
            ("as_slice" | "as_ref", [])
                if id == "as_slice" || matches!(base.ty, Ty::HeapVec(_)) =>
            {
                base.array_view(Ty::Slice(Box::new(t), n))
            }
            ("as_slice" | "as_ref", []) => base,
            ("to_vec", []) => base.array_view(Ty::HeapVec(Box::new(t))),
            ("len", []) => len(&base),
            ("is_empty", []) => slices::compare("==", len(&base), number(0)),
            ("is_ascii" | "trim_ascii" | "trim_ascii_start" | "trim_ascii_end", [])
            | ("eq_ignore_ascii_case", [_]) => self.ascii_slice(&base, id, &args, &mut code)?,
            ("back", []) if base.ty.array().is_none() => {
                // The last index is only needed for Some. Keep subtraction
                // and the checked read behind the same nonempty guard.
                let n = self.save(len(&base), &mut code);
                let valid = slices::compare(">", n.clone(), number(0));
                let last = slices::calc("-", n, number(1));
                slices::checked(valid, item(base, last))
            }
            ("front" | "back", []) | ("get" | "get_unchecked", [_]) => {
                if let Some(E::Range(range)) = args.first() {
                    let bounds = self.slice_range(range, &base, &mut code)?;
                    let out = bounds.read(base.clone(), id == "get", &mut code);
                    return Ok(prefixed(code, out));
                }
                let index = match args.first() {
                    Some(arg) => {
                        let index = self.expr(arg, Some(&Ty::U32))?;
                        self.save(index, &mut code)
                    }
                    None => slices::edge_index(&base, id == "back"),
                };
                let out = item(base.clone(), index.clone());
                if id == "get_unchecked" {
                    guard(&mut code, &index, &base);
                    out
                } else {
                    slices::checked(slices::compare("<", index, len(&base)), out)
                }
            }
            ("map", [f]) if base.ty.array().is_some() => {
                self.array_generate(Some((base, views::View::Owned)), n, f, hint)?
            }
            ("starts_with" | "ends_with" | "strip_prefix" | "strip_suffix", [arg]) => {
                self.prefix_or_suffix(&base, arg, id, &mut code)?
            }
            ("is_sorted" | "is_sorted_by" | "is_sorted_by_key", args) => {
                self.slice_sorted(&base, id, args, &mut code)?
            }
            (
                "binary_search" | "binary_search_by" | "binary_search_by_key" | "partition_point",
                args,
            ) => self.slice_search(&base, id, args, None, &mut code)?,
            ("contains", [arg]) => {
                bounded(n)?;
                let needle = self.expr(arg, Some(&t))?;
                let target = self.save(needle, &mut code);
                slices::contains(&base, target, n)
            }
            _ => return Err(format!("unsupported array operation {id}")),
        };
        Ok(prefixed(code, out))
    }

    // Allocate the closure's environment once. The repeated body below
    // reuses the same capture slots, including private mutable move captures.
    pub(super) fn array_generate(
        &mut self,
        src: Option<(Expr, views::View)>,
        n: u32,
        f: &E,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        bounded(n)?;
        let mut code = vec![];
        let slot = self.locals.len() as u32;
        self.locals.push(Ty::U32);
        let index = Expr::one(Ty::U32, Step::Get(slot));
        let (arg, depth, place) = match src {
            Some((base, mode)) => {
                let place = match mode {
                    views::View::Exclusive(slot) => {
                        Some(borrows::Place::element(slot, index.clone()))
                    }
                    _ => None,
                };
                (item(base, index), mode.depth(), place)
            }
            None => (index, 0, None),
        };
        let t = match hint {
            Some(Ty::Array(t, _)) => Some(&**t),
            _ => None,
        };
        let body = self.inline(f, vec![arg], &[depth], t, Some(&mut code), place)?;
        self.array_item_guard(&body.ty)?;
        if (expr::cost(&body.code) + 3) * n as usize > 16_384 {
            return Err("array callback expands to too many instructions".into());
        }
        let elements = (0..n)
            .map(|i| {
                let mut before = number(i).code;
                before.push(Step::Set(slot));
                prefixed(before, body.clone())
            })
            .collect();
        Ok(prefixed(code, pack(body.ty, elements)))
    }

    pub(super) fn array_assign(
        &mut self,
        ix: &syn::ExprIndex,
        rhs: &E,
        op: Option<&str>,
    ) -> Res<Expr> {
        let mut indices = vec![&*ix.index];
        let mut root = borrows::strip(&ix.expr);
        while let E::Index(inner) = root {
            indices.push(&inner.index);
            root = borrows::strip(&inner.expr);
        }
        if matches!(self.receiver_type(root), Some(Ty::Boxed(_) | Ty::Pinned(_)))
            || matches!(root, E::Unary(_) | E::Try(_) | E::MethodCall(_))
        {
            let lhs = syn::parse_quote!(*(&mut #ix));
            return self.indirect_assignment(&lhs, rhs, op).map(Option::unwrap);
        }
        let name = path(root)?;
        let Some(&(slot, true)) = self.names.get(&name) else {
            return Err("index assignment requires a mutable local array".into());
        };
        self.available(slot)?;
        let ty = self.locals[slot as usize].clone();
        let mut t = &ty;
        for _ in &indices {
            t = t.sequence().ok_or("use set on an SDK collection")?.0;
        }
        let expected = if matches!(op, Some("<<" | ">>")) {
            &Ty::U32
        } else {
            t
        };
        let mut code = vec![];
        let rhs = self.assign_operand(rhs, expected, op)?;
        let mut value = if assignment::place_first(op, t, &rhs.ty) {
            rhs
        } else {
            self.save(rhs, &mut code)
        };
        let mut parents = vec![];
        let mut base = Expr::one(ty, Step::Get(slot));
        for expr in indices[1..].iter().rev() {
            let i = self.expr(expr, Some(&Ty::U32))?;
            let i = self.save(i, &mut code);
            guard(&mut code, &i, &base);
            let child = self.save(item(base.clone(), i.clone()), &mut code);
            parents.push((base, i));
            base = child;
        }
        let index = self.expr(indices[0], Some(&Ty::U32))?;
        let pos = self.save(index, &mut code);
        guard(&mut code, &pos, &base);
        if let Some(op) = op {
            value = self.compound_op(op, item(base.clone(), pos.clone()), value)?;
        }
        let mut updated = put(base, pos, value);
        for (array, i) in parents.into_iter().rev() {
            updated = put(array, i, updated);
        }
        code.extend(updated.code);
        code.push(Step::Set(slot));
        self.write_back(slot, &mut code);
        Ok(prefixed(code, Expr::void()))
    }

    pub(super) fn array_mutate(
        &mut self,
        base: Expr,
        slot: u32,
        m: &syn::ExprMethodCall,
    ) -> Res<Expr> {
        let (t, n) = size(&base.ty);
        let mut code = vec![];
        let args = m.args.iter().collect::<Vec<_>>();
        let out = match (m.method.to_string().as_str(), args.as_slice()) {
            ("make_ascii_uppercase" | "make_ascii_lowercase", []) => {
                self.change_case(&base, slot, m, &mut code)?
            }
            ("swap", [a, b]) => {
                let x = self.expr(a, Some(&Ty::U32))?;
                let x = self.save(x, &mut code);
                let y = self.expr(b, Some(&Ty::U32))?;
                let y = self.save(y, &mut code);
                guard(&mut code, &x, &base);
                guard(&mut code, &y, &base);
                let first = item(base.clone(), x.clone());
                let second = item(base.clone(), y.clone());
                put(put(base, x, second), y, first)
            }
            ("reverse", []) if n == u32::MAX => return self.reverse_heap(slot, m),
            ("reverse", []) if base.ty.array().is_some() => {
                bounded(n)?;
                pack(
                    t.clone(),
                    (0..n)
                        .rev()
                        .map(|i| item(base.clone(), number(i)))
                        .collect(),
                )
            }
            ("sort" | "sort_by" | "sort_by_key" | "sort_by_cached_key", _) => {
                self.stable_sort(&base, slot, m, &mut code)?
            }
            (id, args) => self.slice_update(&base, slot, id, args, &mut code)?,
        };
        code.extend(out.code);
        code.push(Step::Set(slot));
        Ok(prefixed(code, Expr::void()))
    }
}

// Each element points to a distinct fixed index. The whole array remains
// reserved until the last surviving element binding has been consumed.
impl Scope<'_> {
    pub(super) fn array_bindings(
        &mut self,
        local: &syn::Local,
        stmts: &[syn::Stmt],
        at: usize,
        release: &mut BTreeMap<u32, usize>,
        code: &mut Code,
    ) -> Res<bool> {
        let (syn::Pat::Slice(pattern), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        let Some((source, mutable)) = views::elements(&init.expr) else {
            return Ok(false);
        };
        if init.diverge.is_some() {
            return Err("an array of references has a fixed length".into());
        }
        let owner = mutable.then(|| self.writable(source)).transpose()?;
        let input = self.expr(source, None)?;
        let (_, n) = input
            .ty
            .array()
            .ok_or("each_ref and each_mut need a fixed array")?;
        count("reference pattern", pattern.elems.len(), n as usize)?;
        let array = self.save(input, code);
        let mut names = BTreeSet::new();
        for (index, pat) in pattern.elems.iter().enumerate() {
            let id = match pat {
                syn::Pat::Wild(_) => continue,
                syn::Pat::Ident(id) if id.subpat.is_none() && id.by_ref.is_none() => &id.ident,
                _ => return Err("use names or _ in an array reference pattern".into()),
            };
            let name = id.to_string();
            if !names.insert(name.clone()) {
                return Err(format!("duplicate binding {id}"));
            }
            let key = number(index as u32);
            let value = item(array.clone(), key.clone());
            if let Some(slot) = owner {
                self.bind_borrow(id, borrows::Place::element(slot, key), value, code)?;
                let i = at + borrows::last_use(&stmts[at..], &name);
                self.release_after(release, slot, 1 + i);
            } else {
                self.bind_shared(pat, value, 1, code)?;
            }
        }
        Ok(true)
    }
}
