//! Rust windows and disjoint chunks use an ordinal and a saved width.
//! Compute the extent from the available length before adding the
//! offset, including widths near usize::MAX.
use super::*;
use arrays::len;
use slices::{calc, num, require, segment};

pub(in super::super) fn source(m: &MethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "array_windows"
            | "windows"
            | "chunks"
            | "chunks_exact"
            | "rchunks"
            | "rchunks_exact"
            | "chunks_mut"
            | "chunks_exact_mut"
            | "rchunks_mut"
            | "rchunks_exact_mut"
    )
}

struct Layout {
    init: Code,
    base: Expr,
    owner: Option<u32>,
    end: Expr,
    width: Expr,
    fixed: Option<u32>,
    windows: bool,
    exact: bool,
    from_end: bool,
    cap: u32,
}

impl Layout {
    fn parse(scope: &mut Scope<'_>, m: &MethodCall) -> Res<Self> {
        let id = m.method.to_string();
        let exclusive = id.ends_with("_mut");
        let input = match views::slice(&m.receiver) {
            Some((_, false)) if exclusive => {
                return Err("a shared slice cannot yield mutable chunks".into())
            }
            Some((root, _)) => root,
            None => &m.receiver,
        };
        let owner = exclusive.then(|| scope.writable(input)).transpose()?;
        let v = scope.expr(input, None)?;
        let (_, cap) =
            v.ty.sequence()
                .ok_or("use chunks or windows on a Rust array or slice")?;
        let mut init = vec![];
        let base = scope.save(v, &mut init);
        let windows = id.ends_with("windows");
        let exact = id.contains("exact");
        let from_end = id.starts_with('r');
        let array = id == "array_windows";
        count(&id, m.args.len(), usize::from(!array))?;
        let (fixed, w) = if array {
            let n = slices::pieces::width(m)?;
            (Some(n), num(n))
        } else {
            if m.turbofish.is_some() {
                return Err("give windows and chunks a single width argument".into());
            }
            (
                unsigned(&m.args[0]).ok(),
                scope.expr(&m.args[0], Some(&Ty::U32))?,
            )
        };
        let width = scope.save(w, &mut init);
        require(&mut init, predicate(">", width.clone(), num(0)));
        let end = scope.save(len(&base), &mut init);
        Ok(Self {
            init,
            base,
            owner,
            end,
            width,
            fixed,
            windows,
            exact,
            from_end,
            cap,
        })
    }
    fn count(&self) -> Expr {
        let len = self.end.clone();
        let w = self.width.clone();
        if self.windows {
            let n = calc("+", calc("-", len.clone(), w.clone()), num(1));
            select(predicate(">=", len, w), n, num(0))
        } else if self.exact {
            calc("/", len, w)
        } else {
            let n = calc("+", calc("/", calc("-", len.clone(), num(1)), w), num(1));
            select(predicate("==", len, num(0)), num(0), n)
        }
    }
    fn limit(&self) -> Option<u32> {
        let n = match self.fixed {
            Some(0) => 0,
            Some(n) if self.windows => self.cap.saturating_sub(n - 1),
            Some(n) if self.exact => self.cap / n,
            Some(n) => self.cap.div_ceil(n),
            None => self.cap,
        };
        (n <= 64).then_some(n)
    }
}

impl Traversal {
    pub(super) fn chunks(
        scope: &mut Scope<'_>,
        m: &MethodCall,
        limit: Option<u32>,
        backwards: bool,
    ) -> Res<Self> {
        let plan = Layout::parse(scope, m)?;
        let count = plan.count();
        let limit = limit.or_else(|| plan.limit());
        let Layout {
            mut init,
            base,
            end,
            width,
            owner,
            windows,
            from_end,
            fixed,
            exact,
            ..
        } = plan;
        let index = Local::new(scope, num(0), &mut init);
        let mut body = vec![];
        // Forward traversal only needs the remaining length. Use addition
        // by the actual span, even for a width of usize::MAX. Reserve
        // division and multiplication for reverse ordinal navigation.
        let (test, off) = if backwards {
            let total = scope.save(count.clone(), &mut init);
            let test = predicate("<", index.get(), total.clone());
            let pos = calc("-", calc("-", total, index.get()), num(1));
            let off = if windows {
                pos
            } else {
                calc("*", pos, width.clone())
            };
            (test, scope.save(off, &mut body))
        } else {
            let remain = calc("-", end.clone(), index.get());
            let test = if windows || exact {
                predicate(">=", remain, width.clone())
            } else {
                predicate("<", index.get(), end.clone())
            };
            (test, index.get())
        };
        // Save each endpoint once, even for a short final chunk. Reverse
        // chunks cover [lo, end - offset), so end - lo is the new
        // distance from the right. This also avoids adding a huge width.
        let span = |remaining: Expr| {
            if windows || exact {
                width
            } else {
                calc("min", remaining, width)
            }
        };
        let (lo, hi) = if from_end {
            let hi = scope.save_position(calc("-", end.clone(), off), &mut body);
            let lo = calc("-", scope.get(hi), span(scope.get(hi)));
            (scope.save_position(lo, &mut body), hi)
        } else {
            let lo = scope.save_position(off.clone(), &mut body);
            let width = span(calc("-", end.clone(), off.clone()));
            (lo, scope.save_position(calc("+", off, width), &mut body))
        };
        let advance = if backwards || windows {
            index.change("+")
        } else {
            let mut edge = scope.get(if from_end { lo } else { hi });
            // A mutable binding may be shortened by split_off_mut.
            // Its private cursor must not change the next iteration.
            if owner.is_some() {
                edge = scope.save(edge, &mut body);
            }
            index.set(if from_end { calc("-", end, edge) } else { edge })
        };
        let value = segment(&base, scope.get(lo), scope.get(hi));
        let item = if m.method == "array_windows" {
            let (t, _) = base.ty.sequence().unwrap();
            value.array_view(Ty::Array(Box::new(t.clone()), fixed.unwrap()))
        } else {
            value
        };
        Ok(Self {
            init,
            test,
            body,
            advance,
            limit,
            size: Some(Size::Exact(count)),
            depth: 1,
            item: Some(item),
            place: owner.map(|slot| borrows::Place::window(slot, lo, hi)),
        })
    }
}

impl Scope<'_> {
    pub(in super::super) fn chunk_remainder(
        &mut self,
        source: &MethodCall,
        m: &MethodCall,
    ) -> Res<(Option<borrows::Place>, Expr)> {
        let mut plan = Layout::parse(self, source)?;
        if !plan.exact
            || !m.args.is_empty()
            || m.turbofish.is_some()
            || (m.method == "into_remainder" && plan.owner.is_none())
        {
            return Err(
                "use remainder() on exact chunks or into_remainder() on exact mutable chunks"
                    .into(),
            );
        }
        let n = calc("%", plan.end.clone(), plan.width);
        let (lo, hi) = if plan.from_end {
            (num(0), n)
        } else {
            (calc("-", plan.end.clone(), n), plan.end)
        };
        let lo = self.save_position(lo, &mut plan.init);
        let hi = self.save_position(hi, &mut plan.init);
        let tail = segment(&plan.base, self.get(lo), self.get(hi));
        let place = plan.owner.map(|slot| borrows::Place::window(slot, lo, hi));
        Ok((place, pattern::append(plan.init, tail)))
    }
}
