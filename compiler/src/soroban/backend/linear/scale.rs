//! Specialize (i128 widened to I256) * (u32 widened to I256) / d.
//! The exact signed product needs at most 160 bits. Only the final
//! conversion back to i128 can overflow. Keep that conversion's original
//! position and its distinction between None and an unwrap trap.
use super::*;

pub(super) fn operation(c: &Call) -> bool {
    c.ret == Ty::I256 || c.args.contains(&Ty::I256)
}

fn untouched(code: &[Step], saved: Option<u32>) -> bool {
    code.iter().all(|step| match step {
        Step::Get(i) | Step::Set(i) => Some(*i) != saved,
        Step::Call(c) => !operation(c),
        Step::Block(b) | Step::Old(b) => untouched(b, saved),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            untouched(a, saved) && untouched(b, saved)
        }
        _ => true,
    })
}

// A receiver or other tuple field may be evaluated before the narrowing.
// It cannot observe the saved quotient. No call, alias, branch or loop
// can carry the internal result away from its only consumer.
fn consumer<'a>(m: &Method, rest: &'a [Step]) -> Option<(Option<u32>, &'a [Step])> {
    let (saved, tail) = match rest {
        [Step::Set(i), Step::Get(j), tail @ ..] if i == j => (Some(*i), tail),
        [Step::Set(i), Step::Get(src), Step::Call(field), Step::Get(j), tail @ ..]
            if i == j && i != src && matches!(field.op, Op::Field(_)) && !operation(field) =>
        {
            (Some(*i), tail)
        }
        _ => (None, rest),
    };
    if let Some(i) = saved {
        if m.locals.get(i as usize) != Some(&Ty::I256) {
            return None;
        }
    }
    let [Step::Call(narrow), end @ ..] = tail else {
        return None;
    };
    (narrow.args == [Ty::I256]
        && match &narrow.op {
            Op::Convert => narrow.ret == Ty::I128,
            Op::Optional(Optional::Narrow(Ty::I128)) => narrow.ret == Ty::I128.optional(),
            _ => false,
        })
    .then_some((saved, end))
}

fn divisor(m: &Method) -> Option<u32> {
    let start = m
        .code
        .iter()
        .position(|s| matches!(s,Step::Call(c) if operation(c)))?;
    let (prefix, expr) = m.code.split_at(start);
    let [Step::Call(widen), Step::Get(rate), rest @ ..] = expr else {
        return None;
    };
    if widen.op != Op::Convert || widen.args != [Ty::I128] || widen.ret != Ty::I256 {
        return None;
    }
    let t = m.locals.get(*rate as usize)?;
    let rest = match rest {
        [Step::Call(field), tail @ ..]
            if matches!(field.op, Op::Field(_))
                && field.ret == Ty::U32
                && field.args == std::slice::from_ref(t)
                && !operation(field) =>
        {
            tail
        }
        _ if *t == Ty::U32 => rest,
        _ => return None,
    };
    let [Step::Call(cast), Step::Call(again), Step::Call(mul), Step::Call(k), Step::Call(div), rest @ ..] =
        rest
    else {
        return None;
    };
    let math = |c: &Call, op: &str| {
        matches!(&c.op,Op::Arithmetic(n)if n==op)
            && c.args == [Ty::I256, Ty::I256]
            && c.ret == Ty::I256
    };
    if !matches!(cast.op, Op::IntCast | Op::Convert)
        || cast.args != [Ty::U32]
        || cast.ret != Ty::I128
        || widen != again
        || !math(mul, "*")
        || !math(div, "/")
        || k.ret != Ty::I256
        || !k.args.is_empty()
    {
        return None;
    }
    let Op::Literal(literal) = &k.op else {
        return None;
    };
    let d = literal.parse::<u32>().ok()?;
    let (saved, end) = consumer(m, rest)?;
    (d != 0 && Some(*rate) != saved && untouched(prefix, saved) && untouched(end, saved))
        .then_some(d)
}

impl Space {
    pub(in super::super) fn plan_scales(p: &Program, spaces: &mut [Self]) {
        if !p.defs.no_user_conversions() {
            return;
        }
        for (m, space) in p.methods.iter().zip(spaces) {
            if !space.observes_handles {
                space.scale = divisor(m);
            }
        }
    }
}

impl Body<'_> {
    pub(in super::super) fn scaled(&mut self, c: &Call, d: u32) {
        match &c.op {
            // The producer and the divisor still have individual replay
            // sites. Only the product consumes both original operands.
            Op::Literal(n) => self.literal(&Ty::I256, n),
            Op::Arithmetic(s) if s == "*" => self.mul_div_small(d),
            Op::Convert if c.ret == Ty::I128 => {
                self.ops(&[G(0), K(2), I::I64Eq]);
                self.trap_if();
                self.ops(&[G(0)]);
            }
            _ => self.ops(&[G(0)]),
        }
    }

    fn mul_div_small(&mut self, d: u32) {
        let parts = [self.limb(0, &Ty::I128, 0), self.limb(0, &Ty::I128, 1)];
        let [lo, hi] = parts;
        let [negative, rate, carry, tmp] = std::array::from_fn(|_| self.temp());
        let d = i64::from(d);
        // Two u32 magnitudes have an exact u64 product. In this case
        // the high word is already zero and remains zero after division.
        self.ops(&[
            G(1),
            K(8),
            I::I64ShrU,
            S(rate),
            G(lo),
            K(32),
            I::I64ShrU,
            G(hi),
            I::I64Or,
            I::I64Eqz,
            I::If(Block::Empty),
            G(lo),
            G(rate),
            I::I64Mul,
            K(d),
            I::I64DivU,
            S(lo),
            I::Else,
            G(hi),
            K(63),
            I::I64ShrU,
            I::LocalTee(negative),
            I::I32WrapI64,
        ]);
        self.negate_if(parts);

        // A base-2^32 digit times the rate plus the previous carry
        // is at most (2^32 - 1)^2 + (2^32 - 1), strictly below 2^64.
        let digits: [u32; 4] = std::array::from_fn(|_| self.temp());
        for (i, &digit) in digits.iter().enumerate() {
            self.ops(&[G(parts[i / 2])]);
            if i % 2 == 0 {
                self.ops(&[I::I32WrapI64, I::I64ExtendI32U]);
            } else {
                self.ops(&[K(32), I::I64ShrU]);
            }
            self.ops(&[G(rate), I::I64Mul]);
            if i > 0 {
                self.ops(&[G(carry), I::I64Add]);
            }
            self.ops(&[
                I::LocalTee(tmp),
                I::I32WrapI64,
                I::I64ExtendI32U,
                S(digit),
                G(tmp),
                K(32),
                I::I64ShrU,
                S(carry),
            ]);
        }
        // The fifth digit alone establishes overflow when it reaches
        // d. Otherwise each step has a remainder < d and a 32-bit result.
        // Return Void on overflow, even for a later checked unwrap.
        self.optional = true;
        self.ops(&[G(carry), K(d), I::I64GeU]);
        self.trap_if();
        for (i, &digit) in digits.iter().enumerate().rev() {
            self.ops(&[G(carry), K(32), I::I64Shl, G(digit), I::I64Or]);
            if i > 0 {
                self.ops(&[I::LocalTee(tmp), K(d), I::I64RemU, S(carry), G(tmp)]);
            }
            self.ops(&[K(d), I::I64DivU, S(digit)]);
        }
        for (i, out) in [lo, hi].into_iter().enumerate() {
            self.ops(&[
                G(digits[2 * i + 1]),
                K(32),
                I::I64Shl,
                G(digits[2 * i]),
                I::I64Or,
                S(out),
            ]);
        }
        self.restore_sign(parts, negative);
        self.ops(&[I::End]);
        self.encode_words(&parts, &Ty::I128);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/scale.rs"]
mod tests;
