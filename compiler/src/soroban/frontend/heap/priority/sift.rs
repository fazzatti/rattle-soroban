//! Sifting moves one path, then fills the single outstanding hole.
//! Every step moves one level in a tree with at most 31 edges on wasm32.
use super::*;
use iterators::Local;

fn levels(bound: Option<u32>) -> u32 {
    bound.map_or(31, |n| n.max(1).ilog2())
}
fn step(code: &mut Code, test: Expr, mut body: Code, bound: Option<u32>) -> Res<()> {
    body.extend(Expr::void().code);
    code.extend(expr::bounded(test.code, body, bound)?);
    code.push(Step::Drop);
    Ok(())
}

impl Scope<'_> {
    pub(super) fn sift_up(
        &mut self,
        slot: u32,
        pos: Expr,
        value: Expr,
        bound: Option<u32>,
        code: &mut Code,
    ) -> Res<()> {
        let q = self.get(slot);
        let cursor = Local::new(self, pos, code);
        let active = Local::new(self, num(0), code);
        let mut body = vec![];
        let parent = self.save(
            calc("/", calc("-", cursor.get(), num(1)), num(2)),
            &mut body,
        );
        let above = self.save(item(q.clone(), parent.clone()), &mut body);
        let mut swap = vec![];
        assign(
            &mut swap,
            slot,
            arrays::put(q.clone(), cursor.get(), above.clone()),
        );
        swap.extend(cursor.set(parent));
        let stop = active.set(cursor.get());
        let update = select(
            self.ordered_before(above, value.clone(), false)?,
            append(swap, Expr::void()),
            append(stop, Expr::void()),
        );
        body.extend(update.code);
        body.push(Step::Drop);
        step(
            code,
            compare(">", cursor.get(), active.get()),
            body,
            Some(levels(bound)),
        )?;
        assign(code, slot, arrays::put(q, cursor.get(), value));
        Ok(())
    }

    pub(super) fn sift_down(
        &mut self,
        slot: u32,
        from: Expr,
        end: Expr,
        value: Expr,
        bound: Option<u32>,
        code: &mut Code,
    ) -> Res<()> {
        let q = self.get(slot);
        let cursor = Local::new(self, from, code);
        // i < end / 2 iff a left child exists. This guard also proves
        // 2*i+2 fits usize even when only that left child exists.
        let cutoff = Local::new(self, calc("/", end.clone(), num(2)), code);
        let mut body = vec![];
        let left = self.save(
            calc("+", calc("*", cursor.get(), num(2)), num(1)),
            &mut body,
        );
        let right = self.save(calc("+", left.clone(), num(1)), &mut body);
        let first = self.save(item(q.clone(), left.clone()), &mut body);
        let has_right = self.save(compare("<", right.clone(), end), &mut body);
        let other = self.save(
            select(
                has_right.clone(),
                item(q.clone(), right.clone()),
                first.clone(),
            ),
            &mut body,
        );
        // Rust chooses the right child on equality. Ordered values
        // have pure comparisons, so filling the hole at the first
        // suitable position also implements pop's down-then-up repair.
        let choose = self.save(
            select(
                has_right,
                self.ordered_before(first.clone(), other.clone(), true)?,
                flag(false),
            ),
            &mut body,
        );
        let best = self.save(select(choose.clone(), other, first), &mut body);
        let mut swap = vec![];
        assign(
            &mut swap,
            slot,
            arrays::put(q.clone(), cursor.get(), best.clone()),
        );
        swap.extend(cursor.set(select(choose, right, left)));
        let stop = cutoff.set(num(0));
        let update = select(
            self.ordered_before(value.clone(), best, false)?,
            append(swap, Expr::void()),
            append(stop, Expr::void()),
        );
        body.extend(update.code);
        body.push(Step::Drop);
        step(
            code,
            compare("<", cursor.get(), cutoff.get()),
            body,
            Some(levels(bound)),
        )?;
        assign(code, slot, arrays::put(q, cursor.get(), value));
        Ok(())
    }

    pub(super) fn heapify(
        &mut self,
        slot: u32,
        n: Expr,
        bound: Option<u32>,
        code: &mut Code,
    ) -> Res<()> {
        let parent = Local::new(self, calc("/", n.clone(), num(2)), code);
        let mut body = parent.set(calc("-", parent.get(), num(1)));
        let value = self.save(item(self.get(slot), parent.get()), &mut body);
        self.sift_down(slot, parent.get(), n, value, bound, &mut body)?;
        step(
            code,
            compare(">", parent.get(), num(0)),
            body,
            bound.map(|n| n / 2),
        )
    }

    pub(super) fn order_heap(
        &mut self,
        slot: u32,
        n: Expr,
        bound: Option<u32>,
        code: &mut Code,
    ) -> Res<()> {
        let end = Local::new(self, n, code);
        let mut body = end.set(calc("-", end.get(), num(1)));
        let q = self.get(slot);
        let last = self.save(item(q.clone(), end.get()), &mut body);
        let root = item(q.clone(), num(0));
        assign(&mut body, slot, arrays::put(q, end.get(), root));
        self.sift_down(slot, num(0), end.get(), last, bound, &mut body)?;
        step(
            code,
            compare(">", end.get(), num(1)),
            body,
            bound.map(|n| n.saturating_sub(1)),
        )
    }

    // The pinned Rust implementation either rebuilds or sifts the
    // appended suffix up. Heap iteration makes the choice observable.
    pub(super) fn rebuild_tail(
        &mut self,
        slot: u32,
        start: Expr,
        bound: Option<u32>,
        code: &mut Code,
    ) -> Res<()> {
        let n = self.priority_len(slot, bound, code);
        let count = self.save(calc("-", n.clone(), start.clone()), code);
        let log = self.method(start.clone(), "ilog2", vec![], None)?;
        let weight = select(compare("<=", n.clone(), num(2048)), log, num(11));
        let cheaper = select(
            compare("<", start.clone(), count.clone()),
            flag(true),
            compare(
                "<",
                calc("wrapping_mul", num(2), n.clone()),
                calc("wrapping_mul", count.clone(), weight),
            ),
        );
        let mut build = vec![];
        self.heapify(slot, n.clone(), bound, &mut build)?;
        let mut extend = vec![];
        let i = Local::new(self, start.clone(), &mut extend);
        let mut body = vec![];
        let v = self.save(item(self.get(slot), i.get()), &mut body);
        self.sift_up(slot, i.get(), v, bound, &mut body)?;
        body.extend(i.set(calc("+", i.get(), num(1))));
        step(&mut extend, compare("<", i.get(), n.clone()), body, bound)?;
        let choice = select(
            cheaper,
            append(build, Expr::void()),
            append(extend, Expr::void()),
        );
        code.extend(select(compare("<", start, n), choice, Expr::void()).code);
        code.push(Step::Drop);
        Ok(())
    }
}
