//! A split takes one snapshot, evaluates its index once, and gives the
//! two pieces disjoint write-back locations. Never read either piece
//! before the length guard succeeds.
use super::*;
use crate::soroban::frontend::views::View;
use syn::Pat;

#[derive(Clone, Copy)]
pub(in super::super) struct Location {
    owner: Option<u32>,
    start: u32,
    end: Option<u32>,
    grouped: bool,
}

impl Location {
    pub(in super::super) fn mode(self) -> View {
        match (self.owner, self.end) {
            (Some(i), Some(end)) if self.grouped => View::Rows(i, self.start, end),
            (Some(i), Some(end)) => View::Window(i, self.start, end),
            (Some(i), None) => View::Item(i, self.start),
            _ => View::Shared,
        }
    }
}

struct Piece {
    value: Expr,
    location: Location,
}

struct Split {
    code: Code,
    guard: Option<Expr>,
    items: [Piece; 2],
}

impl Split {
    fn value(self) -> (Expr, View) {
        let [a, b] = self.items;
        let ty = Ty::Tuple(vec![a.value.ty.clone(), b.value.ty.clone()]);
        let v = Expr::call(Op::Pack(vec![]), vec![a.value, b.value], ty);
        let v = match self.guard {
            Some(ok) => checked(ok, v),
            None => v,
        };
        (
            pattern::append(self.code, v),
            View::Split([a.location, b.location]),
        )
    }
}

pub(in super::super) fn width(m: &syn::ExprMethodCall) -> Res<u32> {
    let Some(syn::GenericArgument::Const(size)) = m
        .turbofish
        .as_ref()
        .filter(|t| t.args.len() == 1)
        .and_then(|t| t.args.first())
    else {
        return Err(format!("specify a constant width with {}::<N>()", m.method));
    };
    let n = unsigned(size)?;
    arrays::bounded(n)?;
    Ok(n)
}

pub(in super::super) fn shared_chunk(name: &str) -> bool {
    matches!(name, "as_array" | "first_chunk" | "last_chunk")
}
fn exclusive_chunk(name: &str) -> bool {
    matches!(name, "as_mut_array" | "first_chunk_mut" | "last_chunk_mut")
}

impl Scope<'_> {
    pub(in super::super) fn slice_source(
        &mut self,
        m: &syn::ExprMethodCall,
        mutable: bool,
        code: &mut Code,
    ) -> Res<(Expr, Option<u32>)> {
        let input = match views::slice(&m.receiver) {
            Some((_, false)) if mutable => {
                return Err("a shared slice cannot yield mutable pieces".into())
            }
            Some((root, _)) => root,
            None => &m.receiver,
        };
        if mutable && self.spec {
            return Err("mutable views belong in the contract body".into());
        }
        let owner = mutable.then(|| self.writable(input)).transpose()?;
        let v = owned_text::view(self.expr(input, None)?);
        if let Some(slot) = owner.filter(|_| matches!(v.ty, Ty::Text(_))) {
            self.mutable_text(slot)?;
        }
        let term = m.method.to_string();
        let text = term.starts_with("split_at")
            || matches!(
                term.as_str(),
                "split" | "rsplit" | "splitn" | "rsplitn" | "split_inclusive"
            );
        if !(text && matches!(v.ty, Ty::Text(_))) {
            v.ty.sequence().ok_or("split a local array or slice")?;
        }
        Ok((self.save(v, code), owner))
    }

    fn piece(
        &mut self,
        base: &Expr,
        owner: Option<u32>,
        start: Expr,
        end: Option<Expr>,
        fixed: Option<u32>,
        code: &mut Code,
    ) -> Piece {
        let start = self.save_position(start, code);
        let end = end.map(|e| self.save_position(e, code));
        let value = match end {
            None => item(base.clone(), index(start)),
            Some(hi) => {
                let v = segment(base, index(start), index(hi));
                if let Some(n) = fixed {
                    let (t, _) = base.ty.sequence().unwrap();
                    v.array_view(Ty::Array(Box::new(t.clone()), n))
                } else {
                    v
                }
            }
        };
        Piece {
            value,
            location: Location {
                owner,
                start,
                end,
                grouped: false,
            },
        }
    }

    fn chunk_projection(&mut self, m: &syn::ExprMethodCall, mutable: bool) -> Res<(Expr, View)> {
        let n = width(m)?;
        let name = m.method.to_string();
        count(&name, m.args.len(), 0)?;
        let mut code = vec![];
        let (base, owner) = self.slice_source(m, mutable, &mut code)?;
        let len = self.save(len(&base), &mut code);
        let exact = name.starts_with("as_");
        let ok = compare(if exact { "==" } else { ">=" }, len.clone(), num(n));
        let (start, end) = if name.starts_with("last") {
            (
                select(ok.clone(), calc("-", len.clone(), num(n)), num(0)),
                len,
            )
        } else {
            (num(0), num(n))
        };
        let part = self.piece(&base, owner, start, Some(end), Some(n), &mut code);
        Ok((
            pattern::append(code, checked(ok, part.value)),
            part.location.mode(),
        ))
    }

    pub(in super::super) fn exclusive_chunk(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<(Expr, View)>> {
        if exclusive_chunk(&m.method.to_string()) {
            self.chunk_projection(m, true).map(Some)
        } else {
            Ok(None)
        }
    }

    fn split_parts(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Split>> {
        let name = m.method.to_string();
        let id = name.as_str();
        if matches!(id, "as_slices" | "as_mut_slices") && m.turbofish.is_none() {
            count(id, m.args.len(), 0)?;
            let mut code = vec![];
            let cut = self.deque_cut(&m.receiver)?;
            let (base, owner) = self.slice_source(m, id == "as_mut_slices", &mut code)?;
            let cut = self.save(cut, &mut code);
            let a = self.piece(&base, owner, num(0), Some(cut.clone()), None, &mut code);
            let b = self.piece(&base, owner, cut, Some(len(&base)), None, &mut code);
            return Ok(Some(Split {
                code,
                guard: None,
                items: [a, b],
            }));
        }
        if matches!(
            id,
            "as_chunks" | "as_chunks_mut" | "as_rchunks" | "as_rchunks_mut"
        ) {
            let width = width(m)?;
            count(id, m.args.len(), 0)?;
            if width == 0 {
                return Err("as_chunks requires a nonzero width".into());
            }
            let mut code = vec![];
            let (base, owner) = self.slice_source(m, id.ends_with("_mut"), &mut code)?;
            let (t, cap) = base.ty.sequence().unwrap();
            let n = cap / width;
            rows::bounded(n)?;
            let size = self.save(len(&base), &mut code);
            let count = self.save(calc("/", size.clone(), num(width)), &mut code);
            let total = calc("*", count.clone(), num(width));
            let back = id.starts_with("as_r");
            let (a, b, x, y) = if back {
                let offset = self.save(calc("-", size.clone(), total), &mut code);
                (offset.clone(), size, num(0), offset)
            } else {
                (num(0), total.clone(), total, size)
            };
            let mut group = self.piece(&base, owner, a, Some(b), None, &mut code);
            let part = self.save(group.value, &mut code);
            let row = Ty::Array(Box::new(t.clone()), width);
            let target = Ty::Slice(Box::new(row), n);
            group.value = rows::group(&part, &target, count);
            group.location.grouped = true;
            let rest = self.piece(&base, owner, x, Some(y), None, &mut code);
            let items = if back { [rest, group] } else { [group, rest] };
            return Ok(Some(Split {
                code,
                guard: None,
                items,
            }));
        }
        if !matches!(
            id,
            "split_at"
                | "split_at_checked"
                | "split_at_mut"
                | "split_at_mut_checked"
                | "split_first"
                | "split_first_mut"
                | "split_last"
                | "split_last_mut"
                | "split_first_chunk"
                | "split_first_chunk_mut"
                | "split_last_chunk"
                | "split_last_chunk_mut"
        ) {
            return Ok(None);
        }
        let at = id.starts_with("split_at");
        let chunk = id.contains("chunk");
        let back = id.starts_with("split_last");
        let mutable = id.contains("_mut");
        count(id, m.args.len(), usize::from(at))?;
        if !chunk && m.turbofish.is_some() {
            return Err("only a fixed chunk needs a width".into());
        }
        let mut code = vec![];
        let (input, slot) = self.slice_source(m, mutable, &mut code)?;
        let text = matches!(input.ty, Ty::Text(_)).then(|| input.ty.clone());
        let input = if text.is_some() {
            text::data(input)?
        } else {
            input
        };
        let len = self.save(len(&input), &mut code);
        let n = chunk.then(|| width(m)).transpose()?;
        let width = if at {
            let mid = self.expr(&m.args[0], Some(&Ty::U32))?;
            self.save(mid, &mut code)
        } else {
            num(n.unwrap_or(1))
        };
        let ok = if text.is_some() {
            text::boundary(&input, &width, &len)
        } else {
            compare("<=", width.clone(), len.clone())
        };
        let guard = if !at || id.ends_with("checked") {
            Some(ok.clone())
        } else {
            require(&mut code, ok.clone());
            None
        };
        let cut = if back {
            select(ok, calc("-", len.clone(), width), num(0))
        } else {
            width
        };
        let cut = self.save(cut, &mut code);
        let (lo, hi, x, y) = if back {
            (cut.clone(), len, num(0), cut)
        } else {
            (num(0), cut.clone(), cut, len)
        };
        let mut edge = self.piece(&input, slot, lo, (at || chunk).then_some(hi), n, &mut code);
        let mut rest = self.piece(&input, slot, x, Some(y), None, &mut code);
        if let Some(ty) = text {
            edge.value = edge.value.array_view(ty.clone());
            rest.value = rest.value.array_view(ty);
        }
        // split_last returns the element first, while split_last_chunk
        // keeps the remainder first.
        let items = if back && chunk {
            [rest, edge]
        } else {
            [edge, rest]
        };
        Ok(Some(Split { code, guard, items }))
    }

    pub(in super::super) fn split_views(&mut self, e: &E) -> Res<Option<(Expr, View)>> {
        let E::MethodCall(m) = borrows::strip(e) else {
            return Ok(None);
        };
        if detach::shared(m) {
            return self.detach(m, false).map(Some);
        }
        if shared_chunk(&m.method.to_string()) {
            return self.chunk_projection(m, false).map(Some);
        }
        if m.method == "split_at"
            || m.method == "split_at_mut"
            || m.method.to_string().starts_with("as_")
        {
            return Ok(None);
        }
        Ok(self.split_parts(m)?.map(Split::value))
    }

    pub(in super::super) fn slice_projection(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<Expr>> {
        let id = m.method.to_string();
        if detach::shared(m) {
            return Ok(Some(self.detach(m, false)?.0));
        }
        if ordering::selection(m) {
            let mut code = vec![];
            let parts = self.selection(m, &mut code)?;
            let fields = parts.into_iter().map(|(_, v)| v).collect::<Vec<_>>();
            let ty = Ty::Tuple(fields.iter().map(|v| v.ty.clone()).collect());
            return Ok(Some(pattern::append(
                code,
                Expr::call(Op::Pack(vec![]), fields, ty),
            )));
        }
        if shared_chunk(&id) {
            return Ok(Some(self.chunk_projection(m, false)?.0));
        }
        if id == "as_flattened" {
            return Ok(Some(self.flattened_view(m, false)?.1));
        }
        if let Some(split) = self.split_parts(m)? {
            if id.contains("_mut") {
                return Err("destructure both mutable pieces at the split".into());
            }
            return Ok(Some(split.value().0));
        }
        Ok(None)
    }

    pub(in super::super) fn bind_pieces(
        &mut self,
        pat: &Pat,
        items: [(Expr, View); 2],
        code: &mut Code,
    ) -> Res<()> {
        let Pat::Tuple(fields) = pat else {
            return Err("use a pair of names for split pieces".into());
        };
        count("split pattern", fields.elems.len(), 2)?;
        let mut seen = BTreeSet::new();
        for (pat, (value, mode)) in fields.elems.iter().zip(items) {
            let mut binding = pat;
            if let Pat::Reference(r) = pat {
                binding = &r.pat;
            }
            if let Pat::Ident(id) = binding {
                if !seen.insert(id.ident.to_string()) {
                    return Err(format!("duplicate binding {}", id.ident));
                }
            }
            if let Some(place) = mode.place(false) {
                match pat {
                    Pat::Wild(_) => {}
                    Pat::Ident(id) if id.by_ref.is_none() && id.subpat.is_none() => {
                        self.bind_borrow(&id.ident, place, value, code)?
                    }
                    _ => return Err("bind a mutable split piece to a name or _".into()),
                }
            } else {
                self.bind_shared(pat, value, 1, code)?;
            }
        }
        Ok(())
    }

    pub(in super::super) fn bind_split(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let (Pat::Tuple(pattern), Some(init)) = (&local.pat, &local.init) else {
            return Ok(false);
        };
        if init.diverge.is_some() {
            return Ok(false);
        }
        let (source, propagate) = match borrows::strip(&init.expr) {
            E::Try(t) => (borrows::strip(&t.expr), true),
            other => (other, false),
        };
        let E::MethodCall(m) = source else {
            return Ok(false);
        };
        let unwrap = m.method == "unwrap" || m.method == "expect";
        let method = if unwrap {
            let E::MethodCall(s) = borrows::strip(&m.receiver) else {
                return Ok(false);
            };
            s
        } else {
            m
        };
        if ordering::selection(method) {
            if unwrap || propagate {
                return Err("selection yields three pieces directly".into());
            }
            self.bind_selection(pattern, method, code)?;
            return Ok(true);
        }
        let Some(mut split) = self.split_parts(method)? else {
            return Ok(false);
        };
        if (unwrap || propagate) != split.guard.is_some() || (unwrap && propagate) {
            return Err("unwrap a checked split before binding both pieces".into());
        }
        if unwrap {
            count(
                &m.method.to_string(),
                m.args.len(),
                usize::from(m.method == "expect"),
            )?;
            if let Some(msg) = m.args.first() {
                combinators::explicit_message(msg)?;
            }
        }
        code.append(&mut split.code);
        if let Some(ok) = split.guard {
            if propagate {
                let (ret, exit) = self.destination();
                let Some(ret @ (Ty::Option(_) | Ty::LocalOption(_))) = ret else {
                    return Err("a checked split with ? needs an Option return type".into());
                };
                let mut stop = outcomes::absent(None, &ret).code;
                stop.push(exit);
                code.extend(ok.code);
                code.push(Step::If(Expr::void().code, stop));
                code.push(Step::Drop);
            } else {
                require(code, ok);
            }
        }
        let deque = if method.method == "as_slices" || method.method == "as_mut_slices" {
            self.deque_slot(&method.receiver)
        } else {
            None
        };
        self.bind_pieces(
            &local.pat,
            split.items.map(|p| (p.value, p.location.mode())),
            code,
        )?;
        if let Some(slot) = deque {
            self.remember_deque_windows(slot, pattern)?;
        }
        Ok(true)
    }

    pub(in super::super) fn split_callback(
        &mut self,
        locations: [Location; 2],
        f: &E,
        input: Expr,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let E::Closure(op) = f else {
            return Err("destructure split pieces in a closure".into());
        };
        count("split callback", op.inputs.len(), 1)?;
        if op.asyncness.is_some()
            || op.capture.is_some()
            || !matches!(op.output, syn::ReturnType::Default)
        {
            return Err("use an ordinary split closure with inferred output".into());
        }
        let names = self.names.clone();
        let loans = self.loaned.clone();
        let mut code = vec![];
        let value = self.save(input, &mut code);
        let a = self.project(value.clone(), "0".into())?;
        let b = self.project(value, "1".into())?;
        self.bind_pieces(
            &op.inputs[0],
            [(a, locations[0].mode()), (b, locations[1].mode())],
            &mut code,
        )?;
        let out = self.callback_body(&op.body, hint)?;
        self.names = names;
        self.loaned = loans;
        Ok(pattern::append(code, out))
    }
}
