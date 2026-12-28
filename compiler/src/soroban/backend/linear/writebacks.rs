//! Fuse the two conditional appends used to return a window to a
//! private fixed array. Keep the original typed sequence for replay.
//! The destination is the *second* append's fresh allocation. Its bound,
//! the other offsets and every loop displacement stay unchanged.
use super::*;

const WIDTH: usize = 11;

#[derive(Clone, PartialEq)]
pub(in super::super) struct Writeback {
    pub(in super::super) args: [Step; 4],
    original: Code,
}

// The intermediate slice must not survive its two alternative readers.
// Count lexical uses before folding any aliases or erasing dead stores.
fn walk(code: &[Step], visit: &mut impl FnMut(&[Step])) {
    for (i, step) in code.iter().enumerate() {
        visit(&code[i..]);
        match step {
            Step::Block(body) => walk(body, visit),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                walk(a, visit);
                walk(b, visit);
            }
            _ => {}
        }
    }
}

fn view(from: &Ty, to: &Ty) -> Step {
    call(Op::Representation, vec![from.clone()], to)
}
fn call(op: Op, args: Vec<Ty>, ret: &Ty) -> Step {
    Step::Call(Call {
        op,
        args,
        ret: ret.clone(),
    })
}
fn constant(n: u32) -> Step {
    call(Op::Literal(n.to_string()), vec![], &Ty::U32)
}

impl Writeback {
    // Check the whole sequence, including the nominal length on the
    // suffix and the exact type of every view. Neither branch may call
    // the host, evaluate user code or write a source local.
    fn candidate(m: &Method, here: &[Step], uses: &[(u32, u32)]) -> Option<(u32, Self)> {
        use Step::{Get, Set};
        let [Get(lo), _, _, Step::If(yes, no), _, Set(tmp), Get(hi), _, _, Step::If(..), _, ..] =
            here
        else {
            return None;
        };
        let ([Get(value), _], [Get(base), ..]) = (yes.as_slice(), no.as_slice()) else {
            return None;
        };
        let owner = m.locals.get(*base as usize)?;
        let middle = m.locals.get(*value as usize)?;
        let (Ty::Array(t, n), Ty::Slice(v, cap)) = (owner, middle) else {
            return None;
        };
        if t != v
            || cap > n
            || uses[*tmp as usize] != (2, 1)
            || m.locals[*tmp as usize] != Ty::Slice(t.clone(), *n)
            || m.locals[*lo as usize] != Ty::U32
            || m.locals[*hi as usize] != Ty::U32
        {
            return None;
        }
        let (prefix, source, target) = if **t == Ty::U8 {
            ("bytes", Ty::BytesN(*n), Ty::Bytes)
        } else {
            ("vec", Ty::Vec(t.clone()), Ty::Vec(t.clone()))
        };
        let temp = &m.locals[*tmp as usize];
        let test = call(
            Op::Arithmetic("==".into()),
            vec![Ty::U32, Ty::U32],
            &Ty::Bool,
        );
        let slice = call(
            Op::Host(format!("{prefix}_slice")),
            vec![source.clone(), Ty::U32, Ty::U32],
            &target,
        );
        let append = call(
            Op::Host(format!("{prefix}_append")),
            vec![target.clone(), target.clone()],
            &target,
        );
        let join = Step::If(
            vec![Get(*value), view(middle, &target)],
            vec![
                Get(*base),
                view(owner, &source),
                constant(0),
                Get(*lo),
                slice.clone(),
                Get(*value),
                view(middle, &target),
                append.clone(),
            ],
        );
        let finish = Step::If(
            vec![Get(*tmp), view(temp, &target)],
            vec![
                Get(*tmp),
                view(temp, &target),
                Get(*base),
                view(owner, &source),
                Get(*hi),
                constant(*n),
                slice,
                append,
            ],
        );
        let original = vec![
            Get(*lo),
            constant(0),
            test.clone(),
            join,
            view(&target, temp),
            Set(*tmp),
            Get(*hi),
            constant(*n),
            test,
            finish,
            view(&target, owner),
        ];
        if here[..WIDTH] != original {
            return None;
        }
        Some((
            *tmp,
            Self {
                args: [Get(*base), Get(*lo), Get(*hi), Get(*value)],
                original,
            },
        ))
    }

    pub(in super::super) fn width(&self) -> usize {
        self.original.len()
    }

    pub(in super::super) fn restore(&self, code: &mut Code) -> Res<()> {
        if !code.ends_with(&self.args) {
            return Err("incorrect private writeback operands".into());
        }
        code.truncate(code.len() - self.args.len());
        code.extend_from_slice(&self.original);
        Ok(())
    }
}

impl Space {
    pub(in super::super) fn prepare_writebacks(p: &Program, spaces: &mut [Self]) {
        let mut occurrences = 0;
        for (m, s) in p.methods.iter().zip(spaces.iter_mut()) {
            if !s.enabled || s.fixed {
                continue;
            }
            let mut uses = vec![(0, 0); m.locals.len()];
            walk(&m.code, &mut |here| match here[0] {
                Step::Get(i) => uses[i as usize].0 += 1,
                Step::Set(i) => uses[i as usize].1 += 1,
                _ => {}
            });
            walk(&m.code, &mut |here| {
                if let Some((slot, write)) = Writeback::candidate(m, here, &uses) {
                    s.writebacks.insert(slot, Box::new(write));
                    occurrences += 1;
                }
            })
        }
        // One five-argument helper replaces the branches and four
        // adapter calls at each site. Require enough sites to cover its
        // body and the extra function's code rent.
        if occurrences < 4 {
            for space in spaces {
                space.writebacks.clear();
            }
        }
    }
    pub(in super::super) fn writeback(&self, here: &[Step]) -> Option<&Writeback> {
        let Step::Set(slot) = here.get(5)? else {
            return None;
        };
        let w = self.writebacks.get(slot)?;
        here.starts_with(&w.original).then_some(w.as_ref())
    }
}

impl Body<'_> {
    pub(in super::super) fn write_window(&mut self) {
        // Arguments are owner, start, end, replacement, destination.
        // A saturated low half makes both comparisons inclusive and
        // independent of the owner's private address. Use actual lengths
        // for both inputs, including zero. Nothing aliases the output.
        let bound = self.temp();
        let prefix = self.temp();
        let suffix = self.temp();
        self.ops(&[
            G(0),
            K(0xffff_ffff),
            I::I64Or,
            I::LocalTee(bound),
            G(1),
            I::I64LtU,
            G(bound),
            G(2),
            I::I64LtU,
            I::I32Or,
        ]);
        self.trap_if();
        // The low words are the U32 tag (4) and an eight-byte-aligned
        // private pointer. Their sum cannot carry into the length.
        self.ops(&[G(1), G(3), I::I64Add, S(prefix)]);
        self.length(0);
        self.length(2);
        self.ops(&[I::I64Sub, I::LocalTee(suffix)]);
        self.length(prefix);
        self.ops(&[I::I64Add]);
        let n = self.checked_size(4);
        self.start(4);
        self.start(0);
        self.length(1);
        self.copy_run();
        self.position(4, 1);
        self.copy_words(3);
        self.position(4, prefix);
        self.position(0, 2);
        self.ops(&[G(suffix)]);
        self.copy_run();
        self.descriptor(4, n);
    }
}
#[cfg(test)]
#[path = "../../../../tests/internal/writebacks.rs"]
mod tests;
