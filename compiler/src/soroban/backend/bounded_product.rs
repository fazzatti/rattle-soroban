//! Prove a magnitude bound for every ordinary signed wide product.
//! Only a checked widening creates a signed-range fact. Passing a value
//! through a private parameter deliberately forgets the strict upper
//! endpoint: an assumption about a caller cannot justify another +1.
use super::*;

pub(super) fn product(c: &Call) -> bool {
    matches!(&c.op, Op::Arithmetic(op) if op == "*")
        && c.args == [Ty::I256, Ty::I256]
        && c.ret == Ty::I256
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fact {
    Unknown,
    One,
    Signed,    // -2^127 ..= 2^127 - 1
    Magnitude, // -2^127 ..= 2^127
}

fn wide_input(sig: &Signature) -> bool {
    sig.args.iter().any(|(_, t)| *t == Ty::I256)
}

struct Analysis<'a> {
    functions: BTreeMap<&'a str, &'a Signature>,
    called: BTreeSet<&'a str>,
    found: bool,
}

impl<'a> Analysis<'a> {
    // Do not reject unrelated collection loops. A product or an incoming
    // edge to a wide parameter, even deep inside a loop, requires a proof.
    fn relevant(&self, code: &[Step]) -> bool {
        code.iter().any(|s| match s {
            Step::Call(c) => product(c),
            Step::Invoke(name) => self
                .functions
                .get(name.as_str())
                .is_none_or(|s| wide_input(s)),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                self.relevant(a) || self.relevant(b)
            }
            Step::Block(b) | Step::Old(b) => self.relevant(b),
            _ => false,
        })
    }

    fn operation(&mut self, c: &Call, args: &[Fact], space: &linear::Space) -> Option<Fact> {
        use Fact::*;
        if c.ret != Ty::I256 {
            return Some(Unknown);
        }
        if !matches!(space.helper(c), Helper::Typed(_)) {
            return None;
        }
        Some(match (&c.op, c.args.as_slice(), args) {
            (Op::Convert, [Ty::I128], [_]) => Signed,
            (Op::Literal(n), [], []) if n == "1" => One,
            (Op::Check, [Ty::I256], [f]) => *f,
            (Op::Arithmetic(op), [Ty::I256, Ty::I256], [Signed, One]) if op == "+" => Magnitude,
            _ if product(c) => {
                if args.contains(&Unknown) {
                    return None;
                }
                self.found = true;
                // A product fits in i256 but is not another narrow input.
                Unknown
            }
            _ => Unknown,
        })
    }

    fn block(
        &mut self,
        owner: &Method,
        code: &'a [Step],
        slots: &mut [Fact],
        space: &linear::Space,
    ) -> Option<Fact> {
        use Fact::*;
        let sig = self.functions[owner.name.as_str()];
        let mut stack = Vec::new();
        for step in code {
            let result = match step {
                Step::Get(i) => *slots.get(*i as usize)?,
                Step::Set(i) => {
                    let fact = stack.pop()?;
                    if fact != Unknown && owner.locals.get(*i as usize) != Some(&Ty::I256) {
                        return None;
                    }
                    *slots.get_mut(*i as usize)? = fact;
                    continue;
                }
                Step::Drop => {
                    stack.pop()?;
                    continue;
                }
                Step::Call(c) => {
                    let at = stack.len().checked_sub(c.args.len())?;
                    let f = self.operation(c, &stack[at..], space)?;
                    stack.truncate(at);
                    f
                }
                Step::Invoke(name) => {
                    if name == &owner.name {
                        return None;
                    }
                    let target = *self.functions.get(name.as_str())?;
                    let at = stack.len().checked_sub(target.args.len())?;
                    if wide_input(target) {
                        // Every incoming argument has an independent proof.
                        // No recursive or forwarded wide assumption counts.
                        if wide_input(sig)
                            || sig.ret == Ty::I256
                            || target
                                .args
                                .iter()
                                .zip(&stack[at..])
                                .any(|((_, t), f)| *t == Ty::I256 && !matches!(f, Signed | One))
                        {
                            return None;
                        }
                        self.called.insert(name);
                    }
                    stack.truncate(at);
                    // Each such callee is itself checked below. It must
                    // return a directly proven signed value on every path.
                    if target.ret == Ty::I256 {
                        if sig.ret == Ty::I256 {
                            return None;
                        }
                        Signed
                    } else {
                        Unknown
                    }
                }
                Step::If(yes, no) => {
                    stack.pop()?;
                    self.block(owner, yes, &mut slots.to_vec(), space)?;
                    self.block(owner, no, slots, space)?;
                    // Do not rely on which arm falls through.
                    slots.fill(Unknown);
                    Unknown
                }
                Step::Return if sig.ret != Ty::I256 => {
                    stack.clear();
                    continue;
                }
                // No early wide returns, loops, block exits or proof-only
                // expressions may hide an alternate producer or call.
                _ => return None,
            };
            stack.push(result);
        }
        Some(stack.pop().unwrap_or(Unknown))
    }
}

pub(super) fn eligible(program: &Program, spaces: &[linear::Space]) -> bool {
    if spaces.len() != program.methods.len()
        || spaces.iter().any(|s| s.observes_handles)
        || !program.defs.no_user_conversions()
    {
        return false;
    }
    let mut analysis = Analysis {
        functions: BTreeMap::new(),
        called: BTreeSet::new(),
        found: false,
    };
    for m in &program.methods {
        let Some(sig) = program.defs.functions.get(&m.name) else {
            return false;
        };
        if (sig.public && (wide_input(sig) || sig.ret == Ty::I256))
            || analysis.functions.insert(&m.name, sig).is_some()
        {
            return false;
        }
    }
    for (m, space) in program.methods.iter().zip(spaces) {
        let sig = analysis.functions[m.name.as_str()];
        if sig.ret != Ty::I256 && !analysis.relevant(&m.code) {
            continue;
        }
        let mut slots = vec![Fact::Unknown; m.locals.len()];
        for (i, (_, ty)) in sig.args.iter().enumerate() {
            if m.locals.get(i) != Some(ty) {
                return false;
            }
            if *ty == Ty::I256 {
                slots[i] = Fact::Magnitude;
            }
        }
        let Some(result) = analysis.block(m, &m.code, &mut slots, space) else {
            return false;
        };
        if sig.ret == Ty::I256 && !matches!(result, Fact::Signed | Fact::One) {
            return false;
        }
    }
    analysis.found
        && analysis
            .functions
            .iter()
            .all(|(name, sig)| !wide_input(sig) || analysis.called.contains(name))
}

#[cfg(test)]
#[path = "../../../tests/internal/bounded_product.rs"]
mod tests;
