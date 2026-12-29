//! Check immediate inputs against i128::MAX without constructing a boxed
//! maximum. The left operand is already on the stack. In x <= MAX - y
//! only a local read may stand between the literal and the two operations.
use super::*;
use I::{I64Const as K, LocalGet as G};

pub(super) const WIDTH: usize = 4;
pub(super) const CEILING_WIDTH: usize = 2;

fn maximum(limit: &Call) -> bool {
    limit.ret == Ty::I128
        && limit.args.is_empty()
        && matches!(&limit.op, Op::Literal(n) if n.parse::<i128>().ok() == Some(i128::MAX))
}

#[derive(Clone, PartialEq)]
pub(super) struct Ceiling {
    limit: Call,
    compare: Call,
}

pub(super) fn ceiling(code: &[Step], space: &linear::Space) -> Option<Box<Ceiling>> {
    let [Step::Call(limit), Step::Call(compare), ..] = code else {
        return None;
    };
    if space.observes_handles
        || !maximum(limit)
        || compare.args != [Ty::I128, Ty::I128]
        || compare.ret != Ty::Bool
        || !matches!(&compare.op, Op::Arithmetic(op) if matches!(op.as_str(), "<" | "=="))
        || !matches!(space.helper(limit), Helper::Typed(_))
        || !matches!(space.helper(compare), Helper::Typed(_))
    {
        return None;
    }
    Some(Box::new(Ceiling {
        limit: limit.clone(),
        compare: compare.clone(),
    }))
}

impl Ceiling {
    pub(super) fn restore(&self, code: &mut Code, address: bool, predicate: bool) -> Res<&Call> {
        if address || predicate {
            return Err("incorrect signed maximum comparison site".into());
        }
        code.push(Step::Call(self.limit.clone()));
        Ok(&self.compare)
    }
}

impl Body<'_> {
    pub(super) fn checked_ceiling(&mut self, test: &Ceiling) {
        // Every signed 56-bit payload is strictly below i128::MAX.
        // Inspect the entire immediate tag. Keep the exact two original
        // operations in the other arm, including object validation, the
        // literal cache and comparison by value across distinct handles.
        let less = matches!(&test.compare.op, Op::Arithmetic(op) if op == "<");
        self.ops(&[
            G(0),
            K(255),
            I::I64And,
            K(Ty::I128.tag().unwrap()),
            I::I64Eq,
            I::If(Block::Result(I64)),
            K(i64::from(less)),
            I::Else,
            G(0),
        ]);
        self.helper(&test.limit);
        self.helper(&test.compare);
        self.ops(&[I::End]);
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Check {
    limit: Call,
    subtract: Call,
    compare: Call,
}

pub(super) fn detect(code: &[Step], space: &linear::Space) -> Option<(Box<Check>, u32)> {
    let [Step::Call(limit), Step::Get(slot), Step::Call(subtract), Step::Call(compare), ..] = code
    else {
        return None;
    };
    if space.observes_handles
        || !maximum(limit)
        || subtract.ret != Ty::I128
        || subtract.args != [Ty::I128, Ty::I128]
        || !matches!(&subtract.op, Op::Arithmetic(op) if op == "-")
        || compare.args != subtract.args
        || compare.ret != Ty::Bool
        || !matches!(&compare.op, Op::Arithmetic(op) if op == "<=")
    {
        return None;
    }
    Some((
        Box::new(Check {
            limit: limit.clone(),
            subtract: subtract.clone(),
            compare: compare.clone(),
        }),
        *slot,
    ))
}

impl Check {
    pub(super) fn restore(&self, code: &mut Code, address: bool, predicate: bool) -> Res<&Call> {
        if address || predicate {
            return Err("incorrect checked headroom site".into());
        }
        let Some(Step::Get(slot)) = code.pop() else {
            return Err("missing checked headroom operand".into());
        };
        code.extend([
            Step::Call(self.limit.clone()),
            Step::Get(slot),
            Step::Call(self.subtract.clone()),
        ]);
        Ok(&self.compare)
    }
}

impl Body<'_> {
    pub(super) fn checked_headroom(&mut self) {
        if self.imports.shared_codec || self.imports.wide_reads {
            // For immediate x,y the bound is always satisfied unless
            // subtraction itself overflows. That happens for every y < 0.
            self.immediate_pair();
            self.ops(&[G(1), K(0), I::I64LtS]);
            self.trap_if();
            self.ops(&[K(1), I::Return, I::End]);
        }
        // As in checked subtraction, read y low then high. A negative y
        // overflows even when x is negative. Trap before accessing x.
        let low = self.limb(1, &Ty::I128, 0);
        let high = self.limb(1, &Ty::I128, 1);
        self.ops(&[G(high), K(0), I::I64LtS]);
        self.trap_if();

        // All 127 magnitude bits of MAX are ones, so subtraction is XOR
        // with MAX. Compare signed high halves first. An equal prefix
        // makes the inclusive comparison of unsigned low halves decisive.
        let left = self.limb(0, &Ty::I128, 1);
        let right = self.temp();
        self.ops(&[
            G(left),
            G(high),
            K(i64::MAX),
            I::I64Xor,
            I::LocalTee(right),
            I::I64Eq,
            I::If(Block::Result(w::ValType::I32)),
            G(0),
        ]);
        self.invoke(Helper::Word(Ty::I128, 0));
        self.ops(&[
            G(low),
            K(-1),
            I::I64Xor,
            I::I64LeU,
            I::Else,
            G(left),
            G(right),
            I::I64LtS,
            I::End,
            I::I64ExtendI32U,
        ]);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/headroom.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/internal/ceiling.rs"]
mod ceiling_tests;
