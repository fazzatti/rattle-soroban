//! Rust's size-halving searches and small-slice insertion sort. A
//! comparator's captured locals are allocated once for the entire call.
mod stable;
use super::*;
use iterators::Local;

fn when(test: Expr, mut body: Code) -> Code {
    body.extend(Expr::void().code);
    let mut code = select(
        test,
        Expr {
            ty: Ty::Void,
            code: body,
        },
        Expr::void(),
    )
    .code;
    code.push(Step::Drop);
    code
}

fn cost(per_step: usize, count: u32) -> Res<()> {
    if per_step * count as usize > 16_384 {
        return Err("slice comparison expands to too many instructions".into());
    }
    Ok(())
}

struct Comparison {
    a: Local,
    b: Local,
    swap: Expr,
}

// Re-reading an object from the SDK may create a new relative handle.
// These Rust values are carried entirely by the immediate word.
fn immediate(ty: &Ty) -> bool {
    match ty {
        Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) => immediate(t),
        _ => matches!(
            ty,
            Ty::U8 | Ty::I8 | Ty::U16 | Ty::I16 | Ty::U32 | Ty::I32 | Ty::Bool | Ty::Char
        ),
    }
}

impl Comparison {
    fn direct(&self) -> bool {
        let left = self.a.get();
        immediate(&left.ty) && self.swap.code == compare("<", left, self.b.get()).code
    }
}

// A strict or inclusive test of a three-way comparison needs just one
// predicate. Match the entire generated tail, including the equality
// branch, both local indices and all three Ordering discriminants.
// Everything before it, including callback effects and traps, stays.
fn scalar_order_test(op: &str, test: Expr) -> Expr {
    if let [prefix @ .., Step::Get(i), Step::Get(j), Step::Call(call), Step::If(..), _, _] =
        test.code.as_slice()
    {
        if let Some(ty) = call.args.first().filter(|ty| immediate(ty)) {
            let get = |slot| Expr::one(ty.clone(), Step::Get(slot));
            let order = order::cmp(get(*i), get(*j));
            let expected = compare(op, order, order::value(0));
            if test.code.ends_with(&expected.code) {
                return pattern::append(prefix.to_vec(), compare(op, get(*i), get(*j)));
            }
        }
    }
    test
}

impl Scope<'_> {
    // Exact candidate schedule, including duplicate keys and a final
    // comparison at the selected lower endpoint. A search on [] never
    // calls the predicate and reports insertion point zero.
    pub(in super::super) fn slice_search(
        &mut self,
        base: &Expr,
        op: &str,
        args: &[&E],
        split: Option<Expr>,
        code: &mut Code,
    ) -> Res<Expr> {
        let (t, cap) = base.ty.sequence().unwrap();
        let size = Local::new(self, len(base), code);
        let lower = Local::new(self, num(0), code);
        let pos = Local::new(self, num(0), code);
        let data = item(base.clone(), pos.get());
        let steps = u32::BITS - cap.saturating_sub(1).leading_zeros();
        let deque = split.is_some();
        // A partition tests membership in a prefix. On the compact
        // slice path the Boolean directly chooses the next endpoint.
        // Keep the deque's initial three-way probe and split unchanged.
        let direct = !deque && steps >= 3 && op == "partition_point";
        let probe = match (op, args) {
            ("binary_search", [input]) => {
                order::comparable(t)?;
                let target = self.expr(input, Some(t))?;
                let target = self.save(target, code);
                let mut step = vec![];
                let key = self.save(data, &mut step);
                pattern::append(step, order::cmp(key, target))
            }
            ("binary_search_by", [f]) => {
                self.callback_with_setup(f, vec![data], &[1], Some(&Ty::Ordering), Some(code))?
            }
            ("binary_search_by_key", [input, f]) => {
                let target = self.expr(input, None)?;
                order::comparable(&target.ty)?;
                let target = self.save(target, code);
                let key =
                    self.callback_with_setup(f, vec![data], &[1], Some(&target.ty), Some(code))?;
                let mut step = vec![];
                let key = self.save(key, &mut step);
                pattern::append(step, order::cmp(key, target))
            }
            ("partition_point", [f]) => {
                let belongs =
                    self.callback_with_setup(f, vec![data], &[1], Some(&Ty::Bool), Some(code))?;
                if direct {
                    belongs
                } else {
                    select(belongs, order::value(-1), order::value(1))
                }
            }
            _ => return Err("invalid slice search arguments".into()),
        };
        let less = |a| compare("<", a, order::value(0));
        // Charge the original expansion allowance, including the
        // omitted selection and its two Ordering literals.
        let probe_cost = expr::cost(&probe.code) + 32 + 3 * usize::from(direct);
        // Rust VecDeque first probes the first item of the back slice.
        // An exact match ends the search immediately, even among duplicates.
        // Otherwise search just one slice, using absolute logical offsets.
        let matched = if let Some(cut) = split {
            code.extend(pos.set(cut));
            let cmp = self.save(
                select(
                    compare("<", pos.get(), size.get()),
                    probe.clone(),
                    order::value(1),
                ),
                code,
            );
            let found = self.save(compare("==", cmp.clone(), order::value(0)), code);
            let left = compare(">", cmp, order::value(0));
            code.extend(lower.set(select(left.clone(), num(0), pos.get())));
            let right_size = calc("-", size.get(), pos.get());
            let width = select(left, pos.get(), right_size);
            code.extend(size.set(select(found.clone(), num(0), width)));
            found
        } else {
            flag(false)
        };
        let mut step = vec![];
        let half = self.save(calc("/", size.get(), num(2)), &mut step);
        step.extend(pos.set(calc("+", lower.get(), half.clone())));
        // Keep the existing lower endpoint when the key is greater.
        // A duplicate advances, just like Rust's last candidate.
        let advance = if direct {
            probe.clone()
        } else {
            let test = compare("<=", probe.clone(), order::value(0));
            if deque {
                test
            } else {
                scalar_order_test("<=", test)
            }
        };
        step.extend(when(advance, lower.set(pos.get())));
        step.extend(size.set(calc("-", size.get(), half)));
        // A three-probe body already costs more to repeat than the
        // bounded counter. For a slice, keep the same expansion limit
        // and the last endpoint comparison outside the halving loop.
        if !deque {
            cost(probe_cost, steps + 1)?;
        }
        if deque || steps >= 3 {
            // At most 32 halvings for any wasm32 length.
            step.extend(Expr::void().code);
            let test = compare(">", size.get(), num(1)).code;
            if deque {
                // Include the extra initial probe of the back slice.
                let cycle = expr::cost(&test) + expr::cost(&step) + 4;
                cost(probe_cost.max(cycle), steps + 2)?;
            }
            code.push(Step::Bounded(test, step, steps));
            code.push(Step::Drop);
        } else {
            for _ in 0..steps {
                code.extend(when(compare(">", size.get(), num(1)), step.clone()));
            }
        }
        let mut end = pos.set(lower.get());
        if direct {
            // As in the three-way search, evaluate the last probe
            // even for a singleton, never on the empty prefix.
            let offset = select(probe, num(1), num(0));
            let index = calc("+", lower.get(), offset);
            return Ok(select(
                compare("==", size.get(), num(0)),
                lower.get(),
                pattern::append(end, index),
            ));
        }
        let cmp = self.save(probe, &mut end);
        let offset = select(less(cmp.clone()), num(1), num(0));
        let found = compare("==", cmp, order::value(0));
        let index = calc("+", lower.get(), offset);
        let package = |valid, position| {
            if op == "partition_point" {
                position
            } else {
                fallible::pair(valid, position, Ty::U32, Ty::U32)
            }
        };
        let last = pattern::append(end, package(found, index));
        Ok(select(
            compare("==", size.get(), num(0)),
            package(matched, lower.get()),
            last,
        ))
    }

    pub(in super::super) fn slice_sorted(
        &mut self,
        base: &Expr,
        op: &str,
        args: &[&E],
        code: &mut Code,
    ) -> Res<Expr> {
        let (_, cap) = base.ty.sequence().unwrap();
        arrays::bounded(cap)?;
        let next = Local::new(self, num(0), code);
        let element = item(base.clone(), next.get());
        let current = if let ("is_sorted_by_key", [f]) = (op, args) {
            self.callback_with_setup(f, vec![element], &[1], None, Some(code))?
        } else {
            element
        };
        let prior = Local::fresh(self, current.ty.clone());
        let mut step = vec![];
        let key = self.save(current, &mut step);
        let ordered = match (op, args) {
            ("is_sorted", []) | ("is_sorted_by_key", [_]) => {
                order::comparable(&key.ty)?;
                compare("<=", prior.get(), key.clone())
            }
            ("is_sorted_by", [f]) => self.callback_with_setup(
                f,
                vec![prior.get(), key.clone()],
                &[1, 1],
                Some(&Ty::Bool),
                Some(code),
            )?,
            _ => return Err("invalid is_sorted arguments".into()),
        };
        let ok = Local::new(self, flag(true), code);
        step.extend(ok.set(select(
            compare("==", next.get(), num(0)),
            flag(true),
            ordered,
        )));
        step.extend(prior.set(key));
        let cycle = expr::cost(&step) + 15;
        cost(cycle, cap)?;
        if (4..=64).contains(&cap) && cycle * (cap as usize + 1) <= 16_384 {
            // The saved receiver is immutable. Cache its actual length
            // once, including for a prefix of a larger backing array.
            // A failed comparison terminates before the next key is read.
            let end = self.save(len(base), code);
            let test = compare("<", next.get(), end.clone());
            step.extend(next.set(select(ok.get(), calc("+", next.get(), num(1)), end)));
            step.extend(Expr::void().code);
            code.push(Step::Bounded(test.code, step, cap));
            code.push(Step::Drop);
        } else {
            for i in 0..cap {
                code.extend(next.set(num(i)));
                let active = select(ok.get(), compare("<", num(i), len(base)), flag(false));
                code.extend(when(active, step.clone()));
            }
        }
        Ok(ok.get())
    }

    // Keep the sorted prefix in Wasm locals. A conditional swap stops
    // walking left at the first pair which is in order. This also gives
    // the small-slice Rust comparator its actual evaluation order.
    pub(super) fn slice_sort(
        &mut self,
        base: &Expr,
        slot: u32,
        op: &str,
        args: &[&E],
        code: &mut Code,
    ) -> Res<Expr> {
        let (t, n) = base.ty.sequence().unwrap();
        if n > 20 {
            return Err("sort_unstable supports at most 20 local elements".into());
        }
        let compare = self.comparator(t, op, args, code)?;
        self.sorted(base, slot, &compare, None, code)
    }

    fn comparator(&mut self, t: &Ty, op: &str, args: &[&E], code: &mut Code) -> Res<Comparison> {
        let a = Local::fresh(self, t.clone());
        let b = Local::fresh(self, t.clone());
        let swap = match (op, args) {
            ("sort" | "sort_unstable" | "select_nth_unstable", []) => {
                order::comparable(t)?;
                self.ordered_before(a.get(), b.get(), false)?
            }
            ("sort_by" | "sort_unstable_by" | "select_nth_unstable_by", [f]) => {
                let v = self.callback_with_setup(
                    f,
                    vec![a.get(), b.get()],
                    &[1, 1],
                    Some(&Ty::Ordering),
                    Some(code),
                )?;
                compare("<", v, order::value(0))
            }
            ("sort_by_key" | "sort_unstable_by_key" | "select_nth_unstable_by_key", [f]) => {
                let input = Local::fresh(self, t.clone());
                let body =
                    self.callback_with_setup(f, vec![input.get()], &[1], None, Some(code))?;
                order::comparable(&body.ty)?;
                let left = pattern::append(input.set(a.get()), body.clone());
                let right = pattern::append(input.set(b.get()), body);
                if matches!(left.ty, Ty::Tuple(_)) {
                    let mut keys = vec![];
                    let a = self.save(left, &mut keys);
                    let b = self.save(right, &mut keys);
                    pattern::append(keys, self.ordered_before(a, b, false)?)
                } else {
                    compare("<", left, right)
                }
            }
            _ => return Err("invalid sort_unstable arguments or selection comparator".into()),
        };
        Ok(Comparison { a, b, swap })
    }

    fn sorted(
        &mut self,
        base: &Expr,
        slot: u32,
        compare_with: &Comparison,
        interior_len: Option<&Expr>,
        code: &mut Code,
    ) -> Res<Expr> {
        let (t, n) = base.ty.sequence().unwrap();
        let Comparison { a, b, swap } = compare_with;
        cost(expr::cost(&swap.code) + 20, n * n.saturating_sub(1) / 2)?;
        let direct = compare_with.direct();
        let swap = scalar_order_test("<", swap.clone());
        let fixed = base.ty.array().is_some();
        // Only the non-endpoint arm of selection supplies interior_len.
        // Its checked rank k satisfies 0 < k and k + 1 < len, so the
        // first three elements must exist. Every write preserves length.
        let guaranteed = if fixed {
            n
        } else if interior_len.is_some() {
            3
        } else {
            0
        };
        let size = if fixed || n == 0 {
            len(base)
        } else {
            interior_len
                .cloned()
                .unwrap_or_else(|| self.save(len(base), code))
        };
        let mut cells: Vec<Local> = vec![];
        for i in 0..n {
            let cell = Local::fresh(self, t.clone());
            let mut step = cell.set(item(base.clone(), num(i)));
            cells.push(cell);
            let mut next = vec![];
            for pair in cells.windows(2) {
                let (test, mut move_left) = if direct {
                    // Compare in place. A pair already in order needs no
                    // copies at all, and a swap uses one temporary.
                    let test = compare("<", pair[1].get(), pair[0].get());
                    let mut moves = a.set(pair[1].get());
                    moves.extend(pair[1].set(pair[0].get()));
                    moves.extend(pair[0].set(a.get()));
                    (test, moves)
                } else {
                    let mut args = a.set(pair[1].get());
                    args.extend(b.set(pair[0].get()));
                    let mut moves = pair[0].set(a.get());
                    moves.extend(pair[1].set(b.get()));
                    (pattern::append(args, swap.clone()), moves)
                };
                move_left.extend(next);
                next = when(test, move_left);
            }
            step.extend(next);
            if i < guaranteed {
                code.extend(step)
            } else {
                code.extend(when(compare("<", num(i), size.clone()), step))
            }
        }
        if fixed {
            Ok(arrays::pack(
                t.clone(),
                cells.iter().map(Local::get).collect(),
            ))
        } else {
            for (i, cell) in cells.iter().enumerate() {
                let pos = num(i as u32);
                let write = arrays::put(base.clone(), pos.clone(), cell.get());
                let value = if (i as u32) < guaranteed {
                    write
                } else {
                    select(compare("<", pos, size.clone()), write, base.clone())
                };
                assign(code, slot, value);
            }
            Ok(base.clone())
        }
    }
}

pub(in super::super) fn selection(m: &syn::ExprMethodCall) -> bool {
    matches!(
        m.method.to_string().as_str(),
        "select_nth_unstable" | "select_nth_unstable_by" | "select_nth_unstable_by_key"
    )
}

type Selected = (borrows::Place, Expr);
impl Scope<'_> {
    // The pinned Rust implementation scans for the first minimum or
    // maximum at the ends, swapping that element with the requested one.
    // Interior ranks use insertion sort through length sixteen.
    fn extremum(
        &mut self,
        base: &Expr,
        index: &Expr,
        maximum: &Expr,
        size: &Expr,
        compare_with: &Comparison,
    ) -> Res<Expr> {
        let Comparison { a, b, swap } = compare_with;
        let (t, n) = base.ty.sequence().unwrap();
        cost(expr::cost(&swap.code) + 32, n.saturating_sub(1))?;
        let direct = compare_with.direct();
        let swap = scalar_order_test("<", swap.clone());
        let mut code = vec![];
        let best = Local::new(self, num(0), &mut code);
        // The caller has already checked index < size. The backing row
        // stays immutable until the final exchange, so carry the winning
        // scalar alongside its position and load each challenger once.
        let winner = (n > 1 && immediate(t))
            .then(|| Local::new(self, item(base.clone(), num(0)), &mut code));
        for i in 1..n {
            let mut step = vec![];
            let original = match &winner {
                Some(winner) => winner.get(),
                None => self.save(item(base.clone(), best.get()), &mut step),
            };
            let next = self.save(item(base.clone(), num(i)), &mut step);
            let mut replace = best.set(num(i));
            if let Some(winner) = &winner {
                replace.extend(winner.set(next.clone()));
            }
            let test = if direct {
                select(
                    maximum.clone(),
                    compare("<", original.clone(), next.clone()),
                    compare("<", next, original),
                )
            } else {
                step.extend(a.set(select(maximum.clone(), original.clone(), next.clone())));
                step.extend(b.set(select(maximum.clone(), next, original)));
                swap.clone()
            };
            step.extend(when(test, replace));
            if base.ty.array().is_some() {
                code.extend(step);
            } else {
                code.extend(when(compare("<", num(i), size.clone()), step));
            }
        }
        let old = item(base.clone(), index.clone());
        let chosen = winner.map_or_else(|| item(base.clone(), best.get()), |v| v.get());
        let result = arrays::put(
            arrays::put(base.clone(), best.get(), old),
            index.clone(),
            chosen,
        );
        Ok(pattern::append(code, result))
    }

    pub(super) fn selection(
        &mut self,
        m: &syn::ExprMethodCall,
        code: &mut Code,
    ) -> Res<[Selected; 3]> {
        if m.turbofish.is_some() || m.args.is_empty() {
            return Err("supply an index and infer the selection type".into());
        }
        let (base, owner) = self.slice_source(m, true, code)?;
        let slot = owner.unwrap();
        let (t, n) = base.ty.sequence().unwrap();
        if n > 16 || *t == Ty::Void {
            return Err("selection supports non-unit elements and capacities up to 16".into());
        }
        let selected = self.expr(&m.args[0], Some(&Ty::U32))?;
        let pos = self.save_position(selected, code);
        let k = self.get(pos);
        let args = m.args.iter().skip(1).collect::<Vec<_>>();
        self.loaned.insert(slot);
        let cmp = self.comparator(t, &m.method.to_string(), &args, code)?;
        self.loaned.remove(&slot);
        let stop = self.save_position(len(&base), code);
        let end = self.get(stop);
        require(code, compare("<", k.clone(), end.clone()));
        let after = self.save_position(calc("+", k.clone(), num(1)), code);
        let last = self.save(compare("==", self.get(after), end.clone()), code);
        let boundary = self.extremum(&base, &k, &last, &end, &cmp)?;
        let row = self.get(slot);
        let result = if n <= 2 {
            // No valid rank can be interior. The endpoint expansion
            // budget above also bounds the omitted zero or one pair.
            boundary
        } else {
            let edge = select(last, flag(true), compare("==", k.clone(), num(0)));
            let mut sort = vec![];
            let middle = self.sorted(&row, slot, &cmp, Some(&end), &mut sort)?;
            select(edge, boundary, pattern::append(sort, middle))
        };
        assign(code, slot, result);
        self.write_back(slot, code);
        let start = self.save_position(num(0), code);
        use borrows::Place;
        Ok([
            (
                Place::window(slot, start, pos),
                segment(&row, num(0), k.clone()),
            ),
            (Place::element(slot, k.clone()), item(row.clone(), k)),
            (
                Place::window(slot, after, stop),
                segment(&row, self.get(after), self.get(stop)),
            ),
        ])
    }

    pub(super) fn bind_selection(
        &mut self,
        pat: &syn::PatTuple,
        m: &syn::ExprMethodCall,
        code: &mut Code,
    ) -> Res<()> {
        count("selection pattern", pat.elems.len(), 3)?;
        let values = self.selection(m, code)?;
        let mut seen = BTreeSet::new();
        for (binding, (place, value)) in pat.elems.iter().zip(values) {
            match binding {
                syn::Pat::Wild(_) => {}
                syn::Pat::Ident(id)
                    if id.by_ref.is_none()
                        && id.subpat.is_none()
                        && seen.insert(id.ident.to_string()) =>
                {
                    self.bind_borrow(&id.ident, place, value, code)?;
                }
                _ => return Err("give each selection piece a distinct name or _".into()),
            }
        }
        Ok(())
    }

    pub(in super::super) fn selection_field(
        &mut self,
        f: &syn::ExprField,
    ) -> Res<Option<Selected>> {
        let E::MethodCall(m) = borrows::strip(&f.base) else {
            return Ok(None);
        };
        if !selection(m) {
            return Ok(None);
        }
        let mut code = vec![];
        let values = self.selection(m, &mut code)?;
        if let syn::Member::Unnamed(pos) = &f.member {
            if let Some((place, value)) = values.into_iter().nth(pos.index as usize) {
                return Ok(Some((place, pattern::append(code, value))));
            }
        }
        Err("use .0, .1 or .2 on a slice selection".into())
    }
}
