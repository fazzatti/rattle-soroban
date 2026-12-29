//! Evaluate closed computations on immediate scalar words. The source
//! projection precedes this pass. Replay lifts the reduced Wasm and checks
//! the original rules against its actual constants and remaining guards.
use super::*;

mod ascii;
mod boundaries;
mod carry;
mod indices;
mod strings;
mod views;

fn small(t: &Ty) -> bool {
    matches!(t, Ty::U8 | Ty::I8 | Ty::U16 | Ty::I16 | Ty::U32 | Ty::I32)
}

pub(super) fn literal(c: &Call) -> Option<I256> {
    let Op::Literal(text) = &c.op else {
        return None;
    };
    if !c.args.is_empty() || !(small(&c.ret) || c.ret == Ty::Bool) {
        return None;
    }
    let raw = text.parse().ok()?;
    let (width, signed) = c.ret.integer().unwrap_or((1, false));
    (truncate(raw, width, signed) == raw).then_some(raw)
}

// Includes every syntactic writer, even across mutually exclusive arms.
// Back edges cannot invalidate an incoming, single-assignment fact.
fn count(code: &[Step], writes: &mut [u32], reads: &mut [u32]) -> bool {
    for step in code {
        match step {
            Step::Get(i) => reads[*i as usize] += 1,
            Step::Set(i) => writes[*i as usize] += 1,
            Step::If(a, b) | Step::Bounded(a, b, _) => {
                if !count(a, writes, reads) || !count(b, writes, reads) {
                    return false;
                }
            }
            Step::Block(c) => {
                if !count(c, writes, reads) {
                    return false;
                }
            }
            // Preserve exact shapes for all induction checks.
            Step::While(..) => return false,
            _ => {}
        }
    }
    true
}

struct Facts<'a> {
    types: &'a [Ty],
    writes: Vec<u32>,
    constants: Vec<Option<I256>>,
    canonical: Vec<bool>,
    assigned: Vec<usize>,
}

impl Facts<'_> {
    fn get(&self, s: &Step, ty: &Ty) -> Option<I256> {
        match s {
            Step::Call(c) if &c.ret == ty => literal(c),
            Step::Get(i) if &self.types[*i as usize] == ty => self.constants[*i as usize],
            _ => None,
        }
    }

    // The tag occupies the entire low 32 bits. A source type alone
    // does not prove that reserved bits are zero. Track this only for
    // words actually checked or repacked, and their stable copies.
    fn normalized(&self, step: &Step, ty: &Ty) -> bool {
        match step {
            Step::Get(i) => &self.types[*i as usize] == ty && self.canonical[*i as usize],
            Step::Call(c) if &c.ret == ty && small(ty) => match (&c.op, c.args.as_slice()) {
                (Op::Check, [arg]) => arg == ty && matches!(ty, Ty::U32 | Ty::I32),
                (Op::Convert | Op::IntCast, [arg]) => small(arg),
                // These scalar operations re-encode the word on every
                // successful path. min/max can return an input unchanged.
                (Op::Arithmetic(op), [a, b]) if a == ty && b == ty => matches!(
                    op.as_str(),
                    "+" | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "&"
                        | "|"
                        | "^"
                        | "wrapping_add"
                        | "wrapping_sub"
                        | "wrapping_mul"
                ),
                (
                    Op::Bits(BitOp::Ascii(
                        AsciiOp::ToLower | AsciiOp::ToUpper | AsciiOp::EscapeWidth,
                    )),
                    [_],
                ) => true,
                _ => false,
            },
            _ => false,
        }
    }

    fn identity(&self, c: &Call, code: &[Step]) -> bool {
        let (Op::Convert | Op::IntCast, [from], [.., last]) = (&c.op, c.args.as_slice(), code)
        else {
            return false;
        };
        matches!(c.ret, Ty::I32 | Ty::U32)
            && small(from)
            && from.tag() == c.ret.tag()
            && self.normalized(last, from)
    }

    fn reduce(&self, c: &Call, code: &[Step]) -> Option<I256> {
        match (&c.op, c.args.as_slice(), code) {
            // An internal bounds assertion returns unit. Evaluate a
            // known true guard only. A false or effectful test must run.
            (Op::Assert, [Ty::Bool], [.., last]) if c.ret == Ty::Void => {
                (self.get(last, &Ty::Bool)? == I256::ONE).then_some(I256::ZERO)
            }
            (Op::IntCast | Op::Convert, [from], [.., last]) if small(from) && small(&c.ret) => {
                let x = self.get(last, from)?;
                let (width, signed) = c.ret.integer()?;
                let n = truncate(x, width, signed);
                (c.op == Op::IntCast || n == x).then_some(n)
            }
            // A stable, checked u32 cannot be smaller than zero.
            // Restrict the right operand to a local read. Removing a
            // conversion here could skip its trap or strand its input.
            (Op::Arithmetic(op), [Ty::U32, Ty::U32], [.., zero, rhs @ Step::Get(_)])
                if c.ret == Ty::Bool
                    && op == "<="
                    && self.get(zero, &Ty::U32) == Some(I256::ZERO)
                    && self.normalized(rhs, &Ty::U32) =>
            {
                Some(I256::ONE)
            }
            (Op::Arithmetic(op), [a, b], [.., x, y]) if small(a) || *a == Ty::Bool => {
                let x = self.get(x, a)?;
                let y = self.get(y, b)?;
                if c.ret == Ty::Bool && a == b {
                    return Some(I256::from(u8::from(match op.as_str() {
                        "==" => x == y,
                        "!=" => x != y,
                        "<" => x < y,
                        ">" => x > y,
                        "<=" => x <= y,
                        ">=" => x >= y,
                        _ => return None,
                    })));
                }
                if a != &c.ret || !small(a) || (a != b && !matches!(op.as_str(), "<<" | ">>")) {
                    return None;
                }
                // Keep all failing operations in place. Even a discarded
                // division or checked overflow can abort a live call.
                binary(op, x, y, a).ok()
            }
            _ => None,
        }
    }

    fn rewrite(&mut self, code: &mut Code) {
        let entry = self.assigned.len();
        for mut step in std::mem::take(code) {
            match &mut step {
                Step::Get(id) => {
                    let index = *id as usize;
                    // A Boolean and any integer zero each fit in a
                    // one-byte signed LEB immediate. Replacing the load
                    // cannot add a call to a shared literal helper.
                    if let Some(n) = self.constants[index] {
                        let ty = &self.types[index];
                        if n == I256::ZERO || *ty == Ty::Bool {
                            step = Step::Call(Call {
                                op: Op::Literal(n.to_string()),
                                args: vec![],
                                ret: ty.clone(),
                            });
                        }
                    }
                }
                Step::Drop
                    if matches!(code.last(), Some(Step::Call(Call {
                    op: Op::Literal(k), ret: Ty::Void, args,
                })) if k == "0" && args.is_empty()) =>
                {
                    code.pop();
                    continue;
                }
                Step::Set(i) => {
                    let i = *i as usize;
                    if self.writes[i] == 1 {
                        if let Some(last) = code.last() {
                            self.constants[i] = self.get(last, &self.types[i]);
                            self.canonical[i] = self.normalized(last, &self.types[i]);
                            self.assigned.push(i);
                        }
                    }
                }
                Step::If(a, b) => {
                    if let Some(n) = code.last().and_then(|s| self.get(s, &Ty::Bool)) {
                        let (live, dead) = if n == I256::ONE {
                            (&mut *a, &*b)
                        } else {
                            (&mut *b, &*a)
                        };
                        // Slice writeback generates an untaken append
                        // when a view reaches either boundary. Preserve
                        // user effects, writes and response numbering.
                        // A statically sized iterator can select between
                        // two saved lengths and guard an empty early return.
                        // Never drop a producer, argument check or write.
                        let constant = match dead.as_slice() {
                            [Step::Call(c)] | [Step::Call(c), Step::Return] => {
                                literal(c).is_some()
                                    || (matches!(&c.op, Op::Literal(k) if k == "0")
                                        && matches!(c.ret, Ty::Void | Ty::Option(_))
                                        && c.args.is_empty())
                            }
                            [Step::Get(i)] => self.constants[*i as usize].is_some(),
                            _ => false,
                        };
                        if constant || views::inactive(self.types, dead) {
                            code.pop();
                            self.rewrite(live);
                            code.append(live);
                            continue;
                        }
                    }
                    self.rewrite(a);
                    self.rewrite(b);
                }
                Step::Bounded(a, b, _) => {
                    self.rewrite(a);
                    self.rewrite(b);
                }
                Step::Block(body) => self.rewrite(body),
                Step::Call(c) => {
                    // Indexing first saves its argument for the bounds
                    // assertion. Give the reader the known index as well.
                    // Only the backend has enough information to prove
                    // that the owner itself has a fixed local extent.
                    if let (
                        Op::Host(name),
                        [Ty::Array(_, n), Ty::U32],
                        Some(index @ Step::Get(_)),
                    ) = (&c.op, c.args.as_slice(), code.last_mut())
                    {
                        if name == "vec_get" {
                            if let Some(k) =
                                self.get(index, &Ty::U32).filter(|&k| k < I256::from(*n))
                            {
                                *index = Step::Call(Call {
                                    op: Op::Literal(k.to_string()),
                                    args: vec![],
                                    ret: Ty::U32,
                                });
                            }
                        }
                    }
                    if let Some(n) = self.reduce(c, code) {
                        code.truncate(code.len() - c.args.len());
                        c.op = Op::Literal(n.to_string());
                        c.args.clear();
                    } else if let Some(nonnegative) = sign(c, code.last()) {
                        code.pop();
                        c.op = Op::Bits(BitOp::Sign { nonnegative });
                        c.args.pop();
                    } else if self.identity(c, code) {
                        if c.args[0] == c.ret {
                            continue;
                        }
                        c.op = Op::Representation;
                    }
                }
                _ => {}
            }
            code.push(step);
        }
        // Nothing first initialized in an arm or loop body is assumed
        // on any sibling or at the point where control rejoins.
        for id in self.assigned.drain(entry..) {
            self.constants[id] = None;
            self.canonical[id] = false;
        }
    }
}

// Only the immediate right operand disappears. An object-backed zero
// may have an observable producer, so don't replace a computed value.
fn sign(c: &Call, rhs: Option<&Step>) -> Option<bool> {
    let (Op::Arithmetic(op), [a @ (Ty::I64 | Ty::I128), b], Some(Step::Call(zero))) =
        (&c.op, c.args.as_slice(), rhs)
    else {
        return None;
    };
    (a == b
        && c.ret == Ty::Bool
        && zero.ret == *a
        && zero.args.is_empty()
        && matches!(&zero.op,Op::Literal(k) if k=="0")
        && matches!(op.as_str(), "<" | ">="))
    .then(|| op == ">=")
}

pub(in crate::soroban) fn simplify(p: &mut Program) {
    let (_, observers) = p.handle_graph();
    let copies = objects::byte_copies(p);
    let reuse_strings = strings::eligible(p);
    for (m, observed) in p.methods.iter_mut().zip(observers) {
        if m.iteration.is_some() || m.sum_source.is_some() {
            continue;
        }
        if observed {
            objects::lower(m, p.defs.functions[&m.name].args.len(), &copies);
        }
        let mut writes = vec![0; m.locals.len()];
        let mut reads = vec![0; m.locals.len()];
        if count(&m.code, &mut writes, &mut reads) {
            let argc = p.defs.functions[&m.name].args.len();
            if !observed {
                if reuse_strings {
                    strings::rewrite(m, argc, &mut writes, &mut reads);
                }
                carry::rewrite(&mut m.code, &m.locals, &writes, &reads, argc);
            }
            ascii::rewrite(&mut m.code, &m.locals, &reads, &mut writes, argc);
            if !observed {
                boundaries::rewrite(m, argc, &writes);
            }
            let mut facts = Facts {
                types: &m.locals,
                writes,
                constants: vec![None; m.locals.len()],
                canonical: vec![false; m.locals.len()],
                assigned: vec![],
            };
            facts.rewrite(&mut m.code);
            indices::forward(&facts, &mut m.code, argc);
            forward::route(m, argc);
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/immediate.rs"]
mod tests;
