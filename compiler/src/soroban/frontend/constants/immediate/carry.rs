//! Fuse only the complete unsigned carry or borrow expansion. The source
//! proof has already seen the two wrapping operations and the short-circuit
//! expression. Keep the receiver and both argument snapshots where they ran.
use super::*;
use Step::{Get, Set};

struct Slots<'a> {
    types: &'a [Ty],
    writes: &'a [u32],
    reads: &'a [u32],
    argc: usize,
}

impl Slots<'_> {
    fn site(&self, code: &[Step]) -> Option<(usize, Code)> {
        // r = (x +/- y) +/- bit
        // (r, r < x || (r == x && bit))  (greater-than for borrow)
        let [Get(x), Get(y), Step::Call(first), Get(bit), Step::If(one, zero), Step::Call(second), Set(r), Get(result), Get(a), Get(b), Step::Call(cmp), Step::If(yes, equal), tail @ ..] =
            code
        else {
            return None;
        };
        let [Get(d), Get(e), Step::Call(eq), Step::If(carry, no)] = equal.as_slice() else {
            return None;
        };
        let subtract = match &first.op {
            Op::Arithmetic(op) if op == "wrapping_add" => false,
            Op::Arithmetic(op) if op == "wrapping_sub" => true,
            _ => return None,
        };
        let ty = &first.ret;
        let tmp = *r as usize;
        if !matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64 | Ty::U128)
            || &self.types[*x as usize] != ty
            || &self.types[*y as usize] != ty
            || self.types[*bit as usize] != Ty::Bool
            || &self.types[tmp] != ty
            || tmp < self.argc
            || self.writes[tmp] != 1
            || self.reads[tmp] != 3
            || [result, a, d] != [r; 3]
            || [b, e] != [x; 2]
            || first.args != [ty.clone(), ty.clone()]
            || second != first
            || cmp.args != first.args
            || cmp.ret != Ty::Bool
            || cmp.op != Op::Arithmetic(if subtract { ">" } else { "<" }.into())
            || eq.args != first.args
            || eq.ret != Ty::Bool
            || eq.op != Op::Arithmetic("==".into())
            || *one != Expr::literal(ty.clone(), 1).code
            || *zero != Expr::literal(ty.clone(), 0).code
            || *yes != Expr::literal(Ty::Bool, 1).code
            || *no != Expr::literal(Ty::Bool, 0).code
            || carry.as_slice() != [Get(*bit)]
        {
            return None;
        }

        let pair = Ty::Tuple(vec![ty.clone(), Ty::Bool]);
        let emit = |part| {
            let ret = match part {
                CarryPart::Pair => pair.clone(),
                CarryPart::Low => ty.clone(),
                CarryPart::High => Ty::Bool,
            };
            [
                Get(*x),
                Get(*y),
                Get(*bit),
                Step::Call(Call {
                    op: Op::CarrySum { subtract, part },
                    args: vec![ty.clone(), ty.clone(), Ty::Bool],
                    ret,
                }),
            ]
        };
        let prefix = code.len() - tail.len();
        match tail {
            [Step::Call(pack), rest @ ..]
                if pack.op == Op::Pack(vec![])
                    && pack.args == [ty.clone(), Ty::Bool]
                    && pack.ret == pair =>
            {
                if let [Step::Call(Call {
                    op: Op::Field(key),
                    args,
                    ret,
                }), ..] = rest
                {
                    if args.as_slice() != std::slice::from_ref(&pair) {
                        return None;
                    }
                    let part = match key.as_str() {
                        "0" if ret == ty => CarryPart::Low,
                        "1" if *ret == Ty::Bool => CarryPart::High,
                        _ => return None,
                    };
                    Some((prefix + 2, emit(part).into()))
                } else {
                    Some((prefix + 1, emit(CarryPart::Pair).into()))
                }
            }
            // Tuple scalarization writes the flag first. Both computations
            // must finish before either destination can change an operand.
            [Set(flag), Set(low), ..]
                if *flag as usize >= self.argc
                    && *low as usize >= self.argc
                    && self.types[*flag as usize] == Ty::Bool
                    && &self.types[*low as usize] == ty =>
            {
                let mut out = vec![];
                let need_flag = self.reads[*flag as usize] != 0;
                // Keep a computation even if neither field is read. Decoding
                // an invalid object must still fail at this expression.
                let need_low = !need_flag || self.reads[*low as usize] != 0;
                if need_low {
                    out.extend(emit(CarryPart::Low));
                }
                if need_flag {
                    out.extend(emit(CarryPart::High));
                    out.push(Set(*flag));
                }
                if need_low {
                    out.push(Set(*low));
                }
                Some((prefix + 2, out))
            }
            _ => None,
        }
    }

    fn rewrite(&self, code: &mut Code) {
        let mut at = 0;
        while at < code.len() {
            if let Some((n, replacement)) = self.site(&code[at..]) {
                let next = at + replacement.len();
                code.splice(at..at + n, replacement);
                at = next;
                continue;
            }
            match &mut code[at] {
                Step::If(a, b) | Step::Bounded(a, b, _) => {
                    self.rewrite(a);
                    self.rewrite(b);
                }
                Step::Block(body) => self.rewrite(body),
                _ => {}
            }
            at += 1;
        }
    }
}

pub(super) fn rewrite(code: &mut Code, types: &[Ty], writes: &[u32], reads: &[u32], argc: usize) {
    Slots {
        types,
        writes,
        reads,
        argc,
    }
    .rewrite(code);
}

#[cfg(test)]
#[path = "../../../../../tests/internal/carry_sum.rs"]
mod tests;
