//! A local Rust array has no Soroban handle. Its SDK constructors do.
//! Preserve every operand evaluation at the original array initializer,
//! then build each exposed object at the corresponding constructor call.
//! Any escaping, modified or partially understood row stays on its
//! original path. No memory descriptor crosses a public or private call.
use super::*;

fn connect(
    owner: usize,
    code: &Code,
    names: &BTreeMap<&str, usize>,
    edges: &mut [Vec<usize>],
) -> bool {
    // Relative handles include all earlier allocations in this invocation.
    // Collect every edge even if an observer has already been found.
    let mut observes = false;
    for step in code {
        match step {
            Step::Invoke(name) => {
                let Some(&other) = names.get(name.as_str()) else {
                    // An isolated body may call an opaque method. Its
                    // caller cannot assume object identities are unobserved.
                    observes = true;
                    continue;
                };
                edges[owner].push(other);
                edges[other].push(owner);
            }
            Step::Block(inner) => observes |= connect(owner, inner, names, edges),
            // A raw host import can read or overwrite scratch words, including
            // object handles. Typed SDK transfers are emitted in the backend
            // and never expose a guest-selected address in the source IR.
            Step::Call(Call {
                op: Op::Host(id), ..
            }) if id.contains("linear_memory") => {
                observes = true;
            }
            Step::Call(Call {
                op:
                    Op::Wire(Wire::Payload | Wire::FromPayload | Wire::ShallowEq)
                    | Op::Render(
                        Render::Val
                        | Render::ValList
                        | Render::ValLists(_)
                        | Render::AuthLists(_)
                        | Render::AuthArgs(_),
                    ),
                ..
            }) => observes = true,
            Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                observes |= connect(owner, a, names, edges);
                observes |= connect(owner, b, names, edges);
            }
            _ => {}
        }
    }
    observes
}

impl Program {
    // A caller can observe allocations made by a private helper and the
    // helper can observe its caller's. Use the same closed components
    // here and in the backend's separate scratch-space selection.
    pub(in crate::soroban) fn handle_graph(&self) -> (Vec<Vec<usize>>, Vec<bool>) {
        let p = self;
        let names: BTreeMap<_, _> = p
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.as_str(), i))
            .collect();
        let mut edges = vec![vec![]; p.methods.len()];
        let mut observers: Vec<_> = p
            .methods
            .iter()
            .enumerate()
            .map(|(i, m)| connect(i, &m.code, &names, &mut edges))
            .collect();

        let mut work: Vec<usize> = observers
            .iter()
            .enumerate()
            .filter_map(|(i, &flag)| flag.then_some(i))
            .collect();
        while let Some(i) = work.pop() {
            for &next in &edges[i] {
                if !std::mem::replace(&mut observers[next], true) {
                    work.push(next);
                }
            }
        }
        (edges, observers)
    }
}

// A private function whose entire body copies a byte slice is transparent
// at this boundary. All arguments must still execute at their original
// positions, even when the helper ignores them. Track the number of values
// on either side of the selected argument in the guest calling convention.
type Copies = BTreeMap<String, (usize, usize)>;

pub(super) fn byte_copies(p: &Program) -> Copies {
    let input = Ty::Slice(Box::new(Ty::U8), u32::MAX);
    let same = std::slice::from_ref(&input);
    let mut ids = Copies::new();
    for method in &p.methods {
        let [Step::Get(arg), Step::Call(copy), Step::Call(view)] = method.code.as_slice() else {
            continue;
        };
        let Some(sig) = p.defs.functions.get(&method.name) else {
            continue;
        };
        let index = *arg as usize;
        if !sig.public
            && method.rules.is_empty()
            && matches!(sig.args.get(index), Some((_, t)) if t == &input)
            && sig.ret == Ty::Bytes
            && copy.op == Op::FreshBytes
            && copy.args.as_slice() == same
            && copy.ret == input
            && view.op == Op::Representation
            && view.args.as_slice() == same
            && view.ret == Ty::Bytes
        {
            ids.insert(method.name.clone(), (index, sig.args.len() - 1 - index));
        }
    }
    ids
}

#[derive(Default)]
struct Uses {
    writes: usize,
    nested: bool,
    reads: Vec<usize>,
}

fn uses(code: &[Step], slots: &mut [Uses], nested: bool) {
    for (at, step) in code.iter().enumerate() {
        match step {
            Step::Set(i) => slots[*i as usize].writes += 1,
            Step::Get(i) if nested => slots[*i as usize].nested = true,
            Step::Get(i) => slots[*i as usize].reads.push(at),
            Step::Block(code) => uses(code, slots, true),
            Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                uses(a, slots, true);
                uses(b, slots, true);
            }
            _ => {}
        }
    }
}

struct Snapshot<'a> {
    copies: &'a Copies,
    create: &'a Call,
    view: &'a Call,
    start: u32,
}

impl Snapshot<'_> {
    fn operands(&self) -> impl DoubleEndedIterator<Item = u32> {
        self.start..self.start + self.create.args.len() as u32
    }

    // Scan only a straight-line sequence above the pending slice.
    // Every consumed operand must come from the later expressions. Stop
    // at a control transfer, a different call or a use of the slice.
    fn copy_site(&self, tail: &[Step]) -> Option<(usize, usize)> {
        let mut above = 0usize;
        for (at, step) in tail.iter().enumerate() {
            match step {
                Step::Get(_) => above += 1,
                Step::Call(c) => above = above.checked_sub(c.args.len())? + 1,
                Step::Set(_) | Step::Drop => above = above.checked_sub(1)?,
                Step::Invoke(id) => {
                    let &(before, after) = self.copies.get(id)?;
                    return (after == above).then_some((at, before + after));
                }
                _ => return None,
            }
        }
        None
    }

    fn consumer(
        &self,
        steps: &[Step],
        argc: usize,
        locals: &[Ty],
        slots: &[Uses],
    ) -> Option<Vec<(usize, usize, Code)>> {
        let row = &self.view.ret;
        let vector = &self.create.ret;
        if let [Step::Get(_), Step::Call(fresh), ..] = steps {
            if matches!(
                (&fresh.op, vector),
                (Op::FreshVector, Ty::Vec(_)) | (Op::FreshBytes, Ty::Bytes | Ty::BytesN(_))
            ) && fresh.args.as_slice() == std::slice::from_ref(row)
                && &fresh.ret == row
            {
                let mut code: Code = self.operands().map(Step::Get).collect();
                code.extend([
                    Step::Call(self.create.clone()),
                    Step::Call(self.view.clone()),
                ]);
                return Some(vec![(0, 2, code)]);
            }
        }
        if let [Step::Get(_), Step::Call(to_slice), Step::Call(erase), tail @ ..] = steps {
            if matches!(row,Ty::Array(t,n) if **t==Ty::U8 && to_slice.ret==Ty::Slice(t.clone(),*n))
                && to_slice.op == Op::Representation
                && to_slice.args.as_slice() == std::slice::from_ref(row)
                && erase.op == Op::Representation
                && erase.args.as_slice() == std::slice::from_ref(&to_slice.ret)
                && erase.ret == Ty::Slice(Box::new(Ty::U8), u32::MAX)
            {
                let (at, discard) = self.copy_site(tail)?;
                let mut code = vec![Step::Drop; discard];
                code.extend(self.operands().map(Step::Get));
                code.push(Step::Call(self.create.clone()));
                if vector != &Ty::Bytes {
                    code.push(Step::Call(Call {
                        op: Op::Representation,
                        args: vec![vector.clone()],
                        ret: Ty::Bytes,
                    }));
                }
                // Remove just the view, retaining any intervening effects.
                // Materialize the object at the original invocation.
                return Some(vec![(0, 3, vec![]), (at + 3, 1, code)]);
            }
        }
        // A saved Vec view followed by one push traversal. Neither
        // the empty seed nor a destination local can execute user code.
        let [Step::Get(_), Step::Call(view), Step::Set(tmp), seed, Step::Get(back), Step::Call(extend), ..] =
            steps
        else {
            return None;
        };
        let Ty::Vec(element) = vector else {
            return None;
        };
        let tmp_index = *tmp as usize;
        let usage = &slots[tmp_index];
        if tmp != back
            || tmp_index < argc
            || usage.nested
            || usage.writes != 1
            || usage.reads.len() != 1
            || &locals[tmp_index] != vector
            || view.op != Op::Representation
            || &view.ret != vector
            || view.args.as_slice() != std::slice::from_ref(row)
            || extend.op != Op::ExtendSlice
            || &extend.ret != vector
            || extend.args.len() != 2
            || !extend.args.iter().all(|t| t == vector)
            || !match seed {
                Step::Get(i) => &locals[*i as usize] == vector,
                Step::Call(c) => {
                    matches!(&c.op,Op::Host(id) if id=="vec_new")
                        && c.args.is_empty()
                        && &c.ret == vector
                }
                _ => false,
            }
        {
            return None;
        }
        let mut code = vec![seed.clone()];
        for i in self.operands() {
            code.push(Step::Get(i));
            code.push(Step::Call(Call {
                op: Op::Convert,
                args: vec![(**element).clone()],
                ret: Ty::Val,
            }));
            code.push(Step::Call(Call {
                op: Op::Host("vec_push_back".into()),
                args: vec![vector.clone(), Ty::Val],
                ret: vector.clone(),
            }));
        }
        Some(vec![(0, 6, code)])
    }
}

// Plan every read before dropping the only write. Constrain the expansion
// to small immediate rows. Leave opaque private calls and loop bounds intact.
pub(super) fn lower(method: &mut Method, argc: usize, copies: &Copies) {
    if !method.locals.iter().any(|t| matches!(t, Ty::Array(..))) {
        return;
    }
    let mut slots: Vec<_> = (0..method.locals.len()).map(|_| Uses::default()).collect();
    uses(&method.code, &mut slots, false);
    let mut edits = BTreeMap::new();
    for (at, window) in method.code.windows(3).enumerate() {
        let [Step::Call(create), Step::Call(view), Step::Set(dst)] = window else {
            continue;
        };
        let Ty::Array(element, n @ 0..=256) = &view.ret else {
            continue;
        };
        let i = *dst as usize;
        let usage = &slots[i];
        if i < argc
            || usage.writes != 1
            || usage.nested
            || usage.reads.is_empty()
            || usage.reads[0] <= at + 2
            || method.locals[i] != view.ret
            || view.op != Op::Representation
            || view.args.as_slice() != std::slice::from_ref(&create.ret)
            || !matches!(**element, Ty::U32 | Ty::I32 | Ty::Bool | Ty::U8)
        {
            continue;
        }
        let exact = match (&create.op, &create.ret) {
            (Op::Data(bytes), Ty::BytesN(size)) if size == n && **element == Ty::U8 => {
                create.args.is_empty() && bytes.len() == *n as usize
            }
            (Op::Data(bytes), Ty::Bytes) => {
                **element == Ty::U8 && create.args.is_empty() && bytes.len() == *n as usize
            }
            (Op::Pack(fields), rep) => {
                fields.is_empty()
                    && create.args.len() == *n as usize
                    && create.args.iter().all(|t| t == element.as_ref())
                    && match rep {
                        Ty::Vec(t) => t == element && **t != Ty::U8,
                        Ty::Bytes => **element == Ty::U8,
                        _ => false,
                    }
            }
            _ => false,
        };
        if !exact {
            continue;
        }
        let capture = Snapshot {
            copies,
            create,
            view,
            start: method.locals.len() as u32,
        };
        let Some(reads) = usage
            .reads
            .iter()
            .map(|pos| capture.consumer(&method.code[*pos..], argc, &method.locals, &slots))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        method.locals.extend_from_slice(&create.args);
        // The stack now holds all operands in source order, last on top.
        edits.insert(
            at,
            (3, capture.operands().rev().map(Step::Set).collect::<Code>()),
        );
        for (base, changes) in usage.reads.iter().zip(reads) {
            for (offset, width, code) in changes {
                edits.insert(base + offset, (width, code));
            }
        }
    }
    if !edits.is_empty() {
        let mut old = std::mem::take(&mut method.code).into_iter();
        let mut next = 0;
        for (at, (width, code)) in edits {
            method.code.extend(old.by_ref().take(at - next));
            let _ = old.nth(width - 1);
            method.code.extend(code);
            next = at + width;
        }
        method.code.extend(old);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/objects.rs"]
mod tests;
