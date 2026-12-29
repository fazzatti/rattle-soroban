//! Only the logical sequence crosses the host boundary. These local
//! coordinates reproduce the two physical slices of Rust 1.96 VecDeque.
//! No gap cells are allocated or read.
use super::*;

pub(super) struct Ring {
    pub head: u32,
    pub cap: Expr,
    pub len: Expr,
}

// Rust wraps at the target's usize width before reducing by capacity.
// The distinction is observable for VecDeque<()> because cap == usize::MAX.
fn wrapped(index: Expr, cap: Expr) -> Expr {
    select(
        compare(">=", index.clone(), cap.clone()),
        calc("-", index.clone(), cap),
        index,
    )
}

fn advance(head: Expr, cap: Expr, by: Expr) -> Expr {
    wrapped(calc("wrapping_add", head, by), cap)
}

fn retreat(head: Expr, cap: Expr, by: Expr) -> Expr {
    let offset = calc("wrapping_sub", head, by);
    wrapped(calc("wrapping_add", offset, cap.clone()), cap)
}

impl Ring {
    pub fn capture(s: &mut Scope<'_>, slot: u32, code: &mut Code) -> Res<Self> {
        let head = s.deque_head(slot)?;
        let cap = s.save(s.capacity_of(slot)?, code);
        let len = s.save(len(&s.get(slot)), code);
        Ok(Self { head, cap, len })
    }
    pub fn first(&self, s: &Scope<'_>) -> Expr {
        calc(
            "min",
            self.len.clone(),
            calc("-", self.cap.clone(), s.get(self.head)),
        )
    }
    pub fn shifted(&self, s: &Scope<'_>, by: Expr, forward: bool) -> Expr {
        if forward {
            advance(s.get(self.head), self.cap.clone(), by)
        } else {
            retreat(s.get(self.head), self.cap.clone(), by)
        }
    }
    pub fn prepend(&self, s: &Scope<'_>, slot: u32) -> Res<Expr> {
        Ok(retreat(s.get(self.head), s.capacity_of(slot)?, num(1)))
    }
    pub fn rotate(&self, s: &Scope<'_>, n: Expr, left: bool) -> Expr {
        let other = calc("-", self.len.clone(), n.clone());
        select(
            compare("<=", n.clone(), other.clone()),
            self.shifted(s, n, left),
            self.shifted(s, other, !left),
        )
    }
    pub fn contiguous(&self, s: &mut Scope<'_>, code: &mut Code, zero: bool) {
        if zero {
            assign(code, self.head, num(0));
            return;
        }
        let first = s.save(self.first(s), code);
        let second = s.save(calc("-", self.len.clone(), first.clone()), code);
        let free = s.save(calc("-", self.cap.clone(), self.len.clone()), code);
        let compact = select(
            compare(">", first.clone(), second.clone()),
            free.clone(),
            num(0),
        );
        let move_tail = select(
            compare(">=", free.clone(), second.clone()),
            second.clone(),
            compact,
        );
        let moved = select(compare(">=", free, first), num(0), move_tail);
        assign(
            code,
            self.head,
            select(compare("==", second, num(0)), s.get(self.head), moved),
        );
    }
    pub fn reallocate(
        &self,
        s: &mut Scope<'_>,
        slot: u32,
        shrink: bool,
        code: &mut Code,
    ) -> Res<()> {
        let now = s.capacity_of(slot)?;
        let h = s.get(self.head);
        let first = s.save(self.first(s), code);
        let wrapped = compare("<", first.clone(), self.len.clone());
        let next = if shrink {
            // A wrapped head must stay flush with the new end. An
            // unwrapped run outside the allocation moves to zero.
            let zero = select(
                compare("==", self.len.clone(), num(0)),
                num(0),
                select(compare(">=", h.clone(), now.clone()), num(0), h.clone()),
            );
            select(wrapped, calc("-", now.clone(), first), zero)
        } else {
            // On growth leave a longer head where it was if the short
            // tail fits the new gap. Otherwise shift the head to the end.
            let tail = s.save(calc("-", self.len.clone(), first.clone()), code);
            let fits = compare(">=", calc("-", now.clone(), self.cap.clone()), tail.clone());
            let keep = select(
                compare(">", first.clone(), tail),
                fits,
                Expr::literal(Ty::Bool, 0),
            );
            let shifted = select(keep, h.clone(), calc("-", now.clone(), first));
            select(wrapped, shifted, h.clone())
        };
        assign(
            code,
            self.head,
            select(compare("==", self.cap.clone(), now), h, next),
        );
        Ok(())
    }
}
