//! Rust str case conversion. Unicode's context-sensitive final sigma
//! is decided on the original scalars. Keep at most one pending byte
//! offset instead of rescanning a suffix of combining characters.
use super::*;
use iterators::Local;

struct Sigma {
    previous_cased: Local,
    pending: Local,
}

impl Sigma {
    fn new(scope: &mut Scope<'_>, init: &mut Code) -> Self {
        Self {
            previous_cased: Local::new(scope, Expr::literal(Ty::Bool, 0), init),
            pending: Local::new(scope, num(0), init),
        }
    }

    fn next(&self, scope: &mut Scope<'_>, x: &Expr, out: &Local, code: &mut Code) -> Expr {
        let class = scope.save(
            Expr::call(Op::Unicode(Unicode::Sigma), vec![x.clone()], Ty::U32),
            code,
        );
        let cased = compare("==", class.clone(), num(1));
        let ignored = compare("==", class, num(2));

        // A nonignored cased successor changes the previous ς (cf 82)
        // to σ (cf 83). A separator or end of input keeps the final form.
        let fix = select(
            cased.clone(),
            compare("!=", self.pending.get(), num(0)),
            Expr::literal(Ty::Bool, 0),
        );
        let normal = host_expr(
            "bytes_put",
            vec![
                out.get().array_view(Ty::Bytes),
                self.pending.get(),
                num(0x83),
            ],
            Ty::Bytes,
        );
        code.extend(out.set(select(fix, owned(normal), out.get())));

        let candidate = scope.save(
            select(
                self.previous_cased.get(),
                compare("==", x.clone(), num('Σ' as u32)),
                Expr::literal(Ty::Bool, 0),
            ),
            code,
        );
        // The byte to repair is always the second byte, so offset zero
        // is available as the sentinel. Ignore marks on both sides.
        let len = host_expr("bytes_len", vec![out.get().array_view(Ty::Bytes)], Ty::U32);
        let pending = select(candidate.clone(), calc("+", len, num(1)), num(0));
        code.extend(
            self.pending
                .set(select(ignored.clone(), self.pending.get(), pending)),
        );
        code.extend(
            self.previous_cased
                .set(select(ignored, self.previous_cased.get(), cased)),
        );
        candidate
    }
}

impl Scope<'_> {
    fn append_mapped(&mut self, out: &Local, scalar: Expr, suffix: bool) -> Expr {
        let mut setup = vec![];
        let point = self.save(scalar, &mut setup);
        let bytes = out.get().array_view(Ty::Bytes);
        let push = |base, byte| host_expr("bytes_push", vec![base, byte], Ty::Bytes);
        let byte = push(bytes.clone(), point.clone());
        let lead = calc("|", num(192), calc(">>", point.clone(), num(6)));
        let tail = calc("|", num(128), calc("&", point.clone(), num(63)));
        let pair = owned(push(push(bytes, lead), tail));
        // In Unicode 17 every trailing expansion scalar fits UTF-8's
        // first two widths. The generator checks this over all mappings.
        let high = if suffix {
            pair
        } else {
            let mut multi = vec![];
            let encoded = self.scalar_string(point.clone().array_view(Ty::Char), &mut multi);
            select(
                compare("<", point.clone(), num(2048)),
                pair,
                prefix(multi, join(out.get(), encoded)),
            )
        };
        prefix(
            setup,
            select(compare("<", point, num(128)), owned(byte), high),
        )
    }

    pub(super) fn map_unicode(
        &mut self,
        src: Expr,
        upper: bool,
        limit: Option<u32>,
        mut code: Code,
    ) -> Res<Expr> {
        let table = if upper {
            Unicode::Upper
        } else {
            Unicode::Lower
        };
        let sigma = (!upper).then(|| Sigma::new(self, &mut code));
        let at = Local::new(self, num(0), &mut code);
        let end = self.save(arrays::len(&src), &mut code);
        let out = Local::new(self, owned(heap::empty(&Ty::U8)), &mut code);
        let mut step = vec![];
        let (value, next) = text::decode(self, &src, at.get(), &mut step);
        let point = self.save(value.array_view(Ty::U32), &mut step);
        let lookup = |i| Expr::call(Op::Unicode(table), vec![point.clone(), num(i)], Ty::U32);
        let first = if let Some(sigma) = sigma {
            let final_form = sigma.next(self, &point, &out, &mut step);
            select(final_form, num('ς' as u32), lookup(0))
        } else {
            lookup(0)
        };
        step.extend(out.set(self.append_mapped(&out, first, false)));
        if upper {
            let n = self.save(lookup(3), &mut step);
            for i in 1..3 {
                let expanded = self.append_mapped(&out, lookup(i), true);
                step.extend(out.set(select(compare(">", n.clone(), num(i)), expanded, out.get())));
            }
        } else {
            let (source, suffix) = Unicode::LOWER_SUFFIX;
            let expanded = compare("==", point, num(source as u32));
            let extra = text::literal(suffix.encode_utf8(&mut [0; 4]));
            step.extend(out.set(select(expanded, join(out.get(), extra), out.get())));
        }
        step.extend(at.set(next));
        step.extend(Expr::void().code);
        let cap = src.ty.sequence().unwrap().1;
        let bound = limit.or((cap <= 64).then_some(cap));
        let body = expr::bounded(compare("<", at.get(), end).code, step, bound)?;
        code.extend(control::scoped(body));
        code.push(Step::Drop);
        Ok(prefix(code, out.get()))
    }
}
