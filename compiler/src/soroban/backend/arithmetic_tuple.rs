//! Adjacent operations on one pair of immutable primitive words. The
//! reads may share decoded limbs, but the outputs and checked failure
//! edges remain independent. Reconstruct the entire typed sequence on lift.
use super::*;
use I::{I64Const as K, LocalGet as G};

#[derive(Clone, PartialEq)]
pub(super) struct Tuple {
    members: Vec<Call>,
    // Consecutive wrapping shifts share the first word and one distance.
    shifts: Vec<bool>,
    pack: Call,
}

impl Tuple {
    // From the first operator up to and including the tuple constructor.
    pub(super) fn width(&self) -> usize {
        3 * self.members.len() - 1 + 5 * self.shifts.len()
    }

    pub(super) fn distance(&self) -> Option<usize> {
        (!self.shifts.is_empty()).then_some(3 * self.members.len() - 1)
    }

    pub(super) fn high_products(&self) -> usize {
        if !matches!(self.members[0].args[0], Ty::U128 | Ty::I128) {
            return 0;
        }
        self.members
            .iter()
            .filter(|m| {
                matches!(&m.op,
                    Op::Arithmetic(op) | Op::Optional(Optional::Arithmetic(op))
                    if matches!(op.as_str(), "*" | "wrapping_mul")
                )
            })
            .count()
    }

    pub(super) fn restore(&self, code: &mut Code, address: bool, predicate: bool) -> Res<&Call> {
        let by = if self.shifts.is_empty() {
            None
        } else {
            let Some(Step::Get(slot)) = code.pop() else {
                return Err("missing shared shift operand".into());
            };
            Some(slot)
        };
        let [.., Step::Get(a), Step::Get(b)] = code.as_slice() else {
            return Err("missing arithmetic tuple arguments".into());
        };
        if address || predicate {
            return Err("incorrect arithmetic tuple site".into());
        }
        let pair = [Step::Get(*a), Step::Get(*b)];
        for (i, member) in self.members.iter().enumerate() {
            if i > 0 {
                code.extend_from_slice(&pair);
            }
            code.push(Step::Call(member.clone()));
        }
        if let Some(by) = by {
            for &left in &self.shifts {
                code.extend([pair[0].clone(), Step::Get(by)]);
                code.extend(shift(&self.members[0].args[0], left));
            }
        }
        Ok(&self.pack)
    }
}

// Distinguish an infallible wrapping distance from a checked
// shift, a different mask or a shift of the other operand.
fn shift(ty: &Ty, left: bool) -> [Step; 3] {
    let mask = ty.integer().unwrap().0 - 1;
    [
        Step::Call(Call {
            op: Op::Literal(mask.to_string()),
            args: vec![],
            ret: Ty::U32,
        }),
        Step::Call(Call {
            op: Op::Arithmetic("&".into()),
            args: vec![Ty::U32, Ty::U32],
            ret: Ty::U32,
        }),
        Step::Call(Call {
            op: Op::Arithmetic(if left { "<<" } else { ">>" }.into()),
            args: vec![ty.clone(), Ty::U32],
            ret: ty.clone(),
        }),
    ]
}

fn reuse(call: &Call) -> Option<&str> {
    let Op::Arithmetic(op) = &call.op else {
        return None;
    };
    op.strip_prefix("wrapping_")
        .or_else(|| op.strip_prefix("saturating_"))
}

fn operation(call: &Call, ty: &Ty) -> bool {
    match &call.op {
        Op::Arithmetic(op) => {
            call.ret == *ty
                && matches!(
                    op.as_str(),
                    "+" | "-"
                        | "*"
                        | "&"
                        | "|"
                        | "^"
                        | "wrapping_add"
                        | "wrapping_sub"
                        | "wrapping_mul"
                        | "saturating_add"
                        | "saturating_sub"
                        | "saturating_mul"
                        | "midpoint"
                )
        }
        Op::Optional(Optional::Arithmetic(op)) => {
            matches!(&call.ret, Ty::Option(t) if **t == *ty)
                && matches!(op.as_str(), "+" | "-" | "*" | "/" | "%" | "rem_euclid")
        }
        _ => false,
    }
}

// The repeated loads must identify the very same two logical locals.
// No store, call, expression with effects, or user-defined conversion may
// intervene. Retain allocation counts if any connected method observes
// guest-relative handle numbers. Avoid repeating a large kernel in place.
pub(super) fn detect(prefix: &[Step], code: &[Step], space: &linear::Space) -> Option<Box<Tuple>> {
    let [.., Step::Get(a), Step::Get(b)] = prefix else {
        return None;
    };
    let [Step::Call(first), ..] = code else {
        return None;
    };
    let [ty @ (Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128), rhs] = first.args.as_slice() else {
        return None;
    };
    if ty != rhs || space.observes_handles || !operation(first, ty) {
        return None;
    }
    let mut members = vec![first.clone()];
    let mut rest = &code[1..];
    let mut shifts = vec![];
    let mut distance = None;
    while let [Step::Get(x), Step::Get(y), Step::Call(member), more @ ..] = rest {
        if matches!(member.op, Op::Literal(_)) {
            let tail = rest.get(2..5)?;
            let left = tail == shift(ty, true);
            if x != a
                || y == a
                || y == b
                || distance.is_some_and(|by| by != y)
                || shifts.contains(&left)
                || (!left && tail != shift(ty, false))
            {
                return None;
            }
            distance = Some(y);
            shifts.push(left);
            rest = &rest[5..];
            continue;
        }
        if !shifts.is_empty()
            || x != a
            || y != b
            || member.args != first.args
            || !operation(member, ty)
            || members.contains(member)
        {
            return None;
        }
        members.push(member.clone());
        rest = more;
    }
    let [Step::Call(pack), ..] = rest else {
        return None;
    };
    if members.len() < 2
        || !matches!(&pack.op, Op::Pack(fields) if fields.is_empty())
        || !matches!(&pack.ret, Ty::Tuple(fields) if *fields == pack.args)
        || !members
            .iter()
            .map(|c| &c.ret)
            .chain(shifts.iter().map(|_| ty))
            .eq(&pack.args)
        || space.buffered(pack)
    {
        return None;
    }
    // A 128-bit divider has its own shared kernel. A lone saturating
    // product uses a separate checked kernel. Neither benefits from the
    // cache on its own, so require two operations with direct limb reads.
    let mut reads = 0;
    for c in &members {
        match &c.op {
            Op::Optional(Optional::Arithmetic(op))
                if matches!(op.as_str(), "/" | "%" | "rem_euclid")
                    && matches!(ty, Ty::I128 | Ty::U128) => {}
            Op::Arithmetic(op) if op == "saturating_mul" => {}
            _ => reads += 1,
        }
    }
    (reads >= 2).then(|| {
        Box::new(Tuple {
            members,
            shifts,
            pack: pack.clone(),
        })
    })
}

impl Body<'_> {
    // Arithmetic normally exits its helper on a failed check. Each
    // member now has its own i64 result block. Redirect only that helper's
    // returns to the end of its block, never out of the surrounding tuple.
    fn checked_member(&mut self, call: &Call) {
        self.ops(&[I::Block(Block::Result(I64))]);
        let start = self.code.ops.len();
        self.optional = true;
        self.adapter(call);
        self.optional = false;
        let mut depth = 0;
        for op in &mut self.code.ops[start..] {
            match op {
                I::If(_) | I::Block(_) | I::Loop(_) => depth += 1,
                I::End => depth -= 1,
                I::Return => *op = I::Br(depth),
                _ => {}
            }
        }
        debug_assert_eq!(depth, 0);
        self.ops(&[I::End]);
    }

    pub(super) fn arithmetic_tuple(&mut self, tuple: &Tuple) {
        let ty = &tuple.members[0].args[0];
        let width = ty.integer().unwrap().0 / 64;
        let mut inputs = [[0; 2]; 2];
        for (slot, limbs) in inputs.iter_mut().enumerate() {
            for (i, part) in limbs.iter_mut().take(width as usize).enumerate() {
                *part = self.limb(slot as u32, ty, i);
            }
        }
        self.shared_limbs = Some(inputs);
        let mut checked = BTreeMap::new();
        for (i, call) in tuple.members.iter().enumerate() {
            if let Op::Optional(Optional::Arithmetic(op)) = &call.op {
                self.checked_member(call);
                // A successful primitive checked result is already the
                // correct value for wrapping and saturating arithmetic.
                let name = match op.as_str() {
                    "+" => "add",
                    "-" => "sub",
                    "*" => "mul",
                    _ => continue,
                };
                if tuple.members[i + 1..]
                    .iter()
                    .any(|m| reuse(m) == Some(name))
                {
                    let slot = self.temp();
                    self.ops(&[I::LocalTee(slot)]);
                    checked.insert(name, slot);
                }
            } else if let Some(&slot) = reuse(call).and_then(|name| checked.get(name)) {
                if matches!(&call.op, Op::Arithmetic(op) if op == "saturating_mul") {
                    self.saturating_product(ty, Some(slot));
                } else {
                    self.ops(&[G(slot), K(2), I::I64Eq, I::If(Block::Result(I64))]);
                    self.adapter(call);
                    self.ops(&[I::Else, G(slot), I::End]);
                }
            } else {
                self.adapter(call);
            }
        }
        self.shared_limbs = None;
        if !tuple.shifts.is_empty() {
            // No subsequent tuple member needs the second original
            // operand. Hold the untagged count in that parameter slot.
            self.ops(&[
                G(2),
                K(32),
                I::I64ShrU,
                K(i64::from(64 * width - 1)),
                I::I64And,
                I::LocalSet(1),
            ]);
            for &left in &tuple.shifts {
                self.masked_shift(ty, inputs[0], left);
            }
        }
        self.invoke(Helper::Vector(tuple.pack.args.len()));
    }

    // Terminal bound construction is lazy and cannot affect success.
    // The sign of a product is the XOR of its two high-word signs.
    pub(super) fn saturating_product(&mut self, ty: &Ty, checked: Option<u32>) {
        let slot = if let Some(slot) = checked {
            self.ops(&[G(slot)]);
            slot
        } else {
            let slot = self.temp();
            self.ops(&[G(0), G(1)]);
            self.helper(&Call {
                op: Op::Optional(Optional::Arithmetic("*".into())),
                args: vec![ty.clone(); 2],
                ret: ty.clone().optional(),
            });
            self.ops(&[I::LocalTee(slot)]);
            slot
        };
        self.ops(&[K(2), I::I64Eq, I::If(Block::Result(I64))]);
        let (lo, hi) = ty.bounds();
        let (bits, signed) = ty.integer().unwrap();
        if signed {
            let part = bits as usize / 64 - 1;
            let x = self.limb(0, ty, part);
            let y = self.limb(1, ty, part);
            self.ops(&[
                G(x),
                G(y),
                I::I64Xor,
                K(0),
                I::I64LtS,
                I::If(Block::Result(I64)),
            ]);
            self.literal(ty, &lo);
            self.ops(&[I::Else]);
            self.literal(ty, &hi);
            self.ops(&[I::End]);
        } else {
            self.literal(ty, &hi);
        }
        self.ops(&[I::Else, G(slot), I::End]);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/arithmetic_tuple.rs"]
mod tests;
