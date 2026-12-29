//! Algebra on checked, immediate i32 and u32 words. Keep the payload
//! in the high half throughout. A type alone is insufficient: a raw Val
//! may have a matching tag and nonzero reserved bits. Only specialize an
//! adapter when *all* sites establish both low halves independently.
use super::*;
use I::{I64Const as K, LocalGet as G};

type Low = Option<i64>;
type Slots = BTreeMap<u32, i64>;

// These producers either trap or write a canonical word, even when a
// shared arithmetic adapter must use its general (unpacked) lowering.
fn produces(c: &Call) -> Low {
    let tag = match c.ret {
        Ty::U32 | Ty::I32 => c.ret.tag(),
        _ => return None,
    };
    match (&c.op, c.args.as_slice()) {
        (Op::Check, [a]) if *a == c.ret => tag,
        (Op::Literal(_), []) => tag,
        (Op::Arithmetic(op), [a, b])
            if a == b
                && *a == c.ret
                && matches!(
                    op.as_str(),
                    "+" | "-"
                        | "&"
                        | "|"
                        | "^"
                        | "wrapping_add"
                        | "wrapping_sub"
                        | "saturating_add"
                        | "saturating_sub"
                ) =>
        {
            tag
        }
        _ => None,
    }
}

// Induction at a back edge. A preheader fact survives only when every
// write to that slot, including nested and conditional writes, ends with
// an independently normalizing producer. A copy can depend on a previous
// iteration, so it never discharges this obligation.
fn invariant(code: &[Step], slots: &mut Slots) {
    for (at, step) in code.iter().enumerate() {
        match step {
            Step::Set(i) => {
                let [.., Step::Call(c)] = &code[..at] else {
                    slots.remove(i);
                    continue;
                };
                if slots.get(i).copied() != produces(c) {
                    slots.remove(i);
                }
            }
            Step::Block(body) => invariant(body, slots),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                invariant(a, slots);
                invariant(b, slots);
            }
            _ => {}
        }
    }
}

// Each nested expression starts with its own operands. Forget unknown
// prefixes of the stack across private calls. A join preserves only slot
// facts that agree on both incoming edges. For a loop, either end of a
// back edge may see a write. A block can also be left early.
fn observe<'a>(
    code: &'a [Step],
    slots: &mut Slots,
    eligible: &mut BTreeMap<&'a Call, (usize, bool)>,
) -> Low {
    let mut stack = Vec::<Low>::new();
    for step in code {
        match step {
            Step::Get(i) => stack.push(slots.get(i).copied()),
            Step::Set(i) => {
                if let Some(tag) = stack.pop().flatten() {
                    slots.insert(*i, tag);
                } else {
                    slots.remove(i);
                }
            }
            Step::Drop => {
                stack.pop();
            }
            Step::If(yes, no) => {
                stack.pop();
                let mut left = slots.clone();
                let x = observe(yes, &mut left, eligible);
                let y = observe(no, slots, eligible);
                slots.retain(|i, tag| left.get(i) == Some(tag));
                stack.push(if x == y { x } else { None });
            }
            Step::Block(inner) => {
                observe(inner, slots, eligible);
                slots.clear();
                stack.push(None);
            }
            Step::While(a, b) | Step::Bounded(a, b, _) => {
                invariant(a, slots);
                invariant(b, slots);
                // The final guard also runs on a zero-trip loop. Only
                // the success edge reaches the body.
                observe(a, slots, eligible);
                observe(b, &mut slots.clone(), eligible);
                stack.push(None);
            }
            Step::Call(c) => {
                let n = stack.len().saturating_sub(c.args.len());
                let result = produces(c);
                if result.is_some() && matches!(c.op, Op::Arithmetic(_)) {
                    let ok = stack[n..] == [result, result];
                    let (count, all) = eligible.entry(c).or_insert((0, true));
                    *count += 1;
                    *all &= ok;
                }
                stack.truncate(n);
                stack.push(result);
            }
            _ => stack.clear(),
        }
    }
    stack.pop().flatten()
}

// If b is nonnegative, x+b must be >= x, and x-b must be <= x.
// A negative b reverses both directions strictly. The reserved halves
// are 10 after addition and 0 after subtraction, versus 5 in x. This
// also classifies b == 0 correctly before we restore the result tag.
// Consume the sign of b before reusing its local for the raw result.
fn signed32(sub: bool, saturating: bool) -> Vec<I<'static>> {
    let mut code = vec![
        G(1),
        K(0),
        I::I64LtS,
        G(0),
        G(1),
        if sub { I::I64Sub } else { I::I64Add },
        I::LocalTee(1),
        G(0),
        if sub { I::I64GtS } else { I::I64LtS },
        I::I32Ne,
    ];
    if saturating {
        // x's sign chooses the clamped payload. Flipping all the
        // bits of i32::MAX yields i32::MIN in the lower half.
        code.extend([
            I::If(Block::Result(I64)),
            G(0),
            K(63),
            I::I64ShrS,
            K(i32::MAX as i64),
            I::I64Xor,
            K(32),
            I::I64Shl,
            K(5),
            I::I64Or,
            I::Else,
        ]);
    } else {
        code.extend([I::If(Block::Empty), I::Unreachable, I::End]);
    }
    code.extend([G(1), K(5), if sub { I::I64Or } else { I::I64Sub }]);
    if saturating {
        code.push(I::End);
    }
    code
}

// The two low halves are equal and each tag is below 8. Thus tag+tag
// never carries, and subtracting equal tags never borrows. Unsigned
// addition wraps exactly when the encoded sum is below its first input.
fn specialize(adapter: &mut Adapter, op: &str, tag: i64) {
    let mut code = vec![G(0), G(1)];
    match op {
        "&" => code.push(I::I64And),
        "|" => code.push(I::I64Or),
        "^" => code.extend([I::I64Xor, K(tag), I::I64Or]),
        "wrapping_add" => code.extend([I::I64Add, K(tag), I::I64Sub]),
        "wrapping_sub" => code.extend([I::I64Sub, K(tag), I::I64Or]),
        "+" if tag == 4 => code.extend([
            I::I64Add,
            I::LocalTee(1),
            G(0),
            I::I64LtU,
            I::If(Block::Empty),
            I::Unreachable,
            I::End,
            G(1),
            K(tag),
            I::I64Sub,
        ]),
        "-" if tag == 4 => code.extend([
            I::I64LtU,
            I::If(Block::Empty),
            I::Unreachable,
            I::End,
            G(0),
            G(1),
            I::I64Sub,
            K(tag),
            I::I64Or,
        ]),
        "saturating_add" if tag == 4 => code.extend([
            I::I64Add,
            I::LocalTee(1),
            K(tag),
            I::I64Sub,
            K(adapters::u32val(u32::MAX as usize)),
            G(1),
            G(0),
            I::I64GeU,
            I::Select,
        ]),
        "saturating_sub" if tag == 4 => code.extend([
            I::I64Sub,
            K(tag),
            I::I64Or,
            K(tag),
            G(0),
            G(1),
            I::I64GeU,
            I::Select,
        ]),
        "+" | "-" | "saturating_add" | "saturating_sub" if tag == 5 => {
            code = signed32(
                matches!(op, "-" | "saturating_sub"),
                op.starts_with("saturating_"),
            );
        }
        _ => return,
    }
    // Leave the original implementation and its scratch locals together
    // until a complete replacement has been selected.
    adapter.locals = 0;
    adapter.ops = code;
}

pub(super) fn refine(program: &Program, layout: &Layout, adapters: &mut [Adapter]) {
    let mut eligible = BTreeMap::new();
    for m in &program.methods {
        observe(&m.code, &mut Slots::new(), &mut eligible);
    }
    // Internal relocations were not seen in the method walks. They may
    // use either operand without any preceding validation.
    let indirect: BTreeSet<_> = adapters
        .iter()
        .flat_map(|a| a.checks.iter().map(|&(_, i)| i as usize))
        .collect();
    for (id, (helper, adapter)) in layout.helpers.iter().zip(adapters).enumerate() {
        let Helper::Typed(
            c @ Call {
                op: Op::Arithmetic(op),
                ..
            },
        ) = helper
        else {
            continue;
        };
        if eligible.get(c) != Some(&(layout.uses[id], true))
            || indirect.contains(&id)
            || !adapter.dynamic.is_empty()
            || !adapter.checks.is_empty()
        {
            continue;
        }
        specialize(adapter, op, c.ret.tag().unwrap());
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/tagged.rs"]
mod tests;
