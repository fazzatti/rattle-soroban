//! A fixed, immutable array can cross a private call as (length, address)
//! when every call agrees. Inspect the whole connected component, including
//! callers that would fail local selection. Only public roots calling private
//! leaves are eligible. A leaf has no outgoing calls or descriptor results.
//! An unknown use keeps every member on its original ABI.
use super::*;

// Keep SDK tuple constructors and the public effects on their typed paths.
pub(super) fn buffered(c: &Call) -> bool {
    match &c.op {
        Op::Pack(_) => matches!(c.ret, Ty::Vec(_)),
        Op::Host(name) => name == "vec_get",
        Op::Tally(_) => true,
        _ => false,
    }
}

// Zero storage is not the same as a scalar. Neither a zero-width
// aggregate nor a handle is an admissible element or leaf result.
fn immediate(t: &Ty) -> bool {
    match t {
        Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) | Ty::Option(t) => immediate(t),
        Ty::Void
        | Ty::Bool
        | Ty::Char
        | Ty::Ordering
        | Ty::U8
        | Ty::I8
        | Ty::U16
        | Ty::I16
        | Ty::U32
        | Ty::I32 => true,
        _ => false,
    }
}

fn ordinary(t: &Ty) -> bool {
    match t {
        Ty::Tuple(items) => items.iter().all(ordinary),
        Ty::Option(t) => ordinary(t),
        Ty::Result(ok, err) => ordinary(ok) && ordinary(err),
        Ty::Named(_) | Ty::Error | Ty::Address | Ty::Symbol => true,
        _ => immediate(t),
    }
}

fn row(t: &Ty) -> bool {
    matches!(t, Ty::Array(elem, n) if *n > 0 && **elem != Ty::U8 && immediate(elem))
}

// A fixed array originates at a typed pack and a matching view. There
// is no representation of a raw SDK Vec in this channel.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Value<'a> {
    Word,
    Array(&'a Ty),
}

impl Value<'_> {
    fn fits(self, ty: &Ty) -> bool {
        match self {
            Self::Word => ordinary(ty),
            Self::Array(t) => t == ty,
        }
    }
}

#[derive(Default)]
struct Frame {
    space: Space,
    reads: usize,
    assigned: Vec<u32>,
    root: bool,
}

impl Frame {
    fn call<'a>(
        &mut self,
        c: &'a Call,
        args: &[Value<'a>],
        cyclic: bool,
        steps: &mut std::slice::Iter<'a, Step>,
    ) -> Option<Value<'a>> {
        use Value::*;
        if !args.iter().zip(&c.args).all(|(v, t)| v.fits(t)) {
            return None;
        }
        match (&c.op, args, &c.ret) {
            (Op::Pack(fields), _, Ty::Vec(elem))
                if !cyclic
                    && fields.is_empty()
                    && !args.is_empty()
                    && **elem != Ty::U8
                    && immediate(elem)
                    && c.args.iter().all(|t| t == elem.as_ref()) =>
            {
                let Step::Call(view) = steps.next()? else {
                    return None;
                };
                if view.op != Op::Representation
                    || view.args != std::slice::from_ref(&c.ret)
                    || !matches!(&view.ret, Ty::Array(t,n) if t == elem && *n as usize == args.len())
                {
                    return None;
                }
                let offset = self.space.bytes;
                let end = offset.checked_add(args.len().checked_mul(8)?)?;
                if end > 65536 {
                    return None;
                }
                self.space.offsets.push_back((offset, args.len()));
                self.space.bytes = end;
                Some(Array(&view.ret))
            }
            (Op::Host(name), [Array(Ty::Array(t, _)), Word], out)
                if name == "vec_get" && t.as_ref() == out && c.args[1] == Ty::U32 =>
            {
                self.reads += if cyclic { 2 } else { 1 };
                Some(Word)
            }
            (Op::Tally(_), [Array(Ty::Array(t, _)), Word], Ty::U32) if **t == c.args[1] => {
                self.reads += 2;
                Some(Word)
            }
            // No raw-word inspection, arbitrary host calls, indirect
            // invocations or descriptor casts to ordinary SDK values.
            (op, _, out)
                if args.iter().all(|v| *v == Word)
                    && ordinary(out)
                    && !buffered(c)
                    && match op {
                        Op::Host(name) | Op::ExplicitHost(name) => {
                            self.root && name == "require_auth"
                        }
                        Op::Storage(..) | Op::Event(_) => self.root,
                        Op::Render(_) | Op::External(_) | Op::Wire(_) => false,
                        _ => true,
                    } =>
            {
                Some(Word)
            }
            _ => None,
        }
    }

    // A branch, block exit or return may yield a word, never a descriptor.
    // Only a dominating assignment initializes an array local. Loops may
    // repeatedly read immutable slots, but cannot allocate a new snapshot.
    fn block(&mut self, p: &Program, m: &Method, code: &[Step], cyclic: bool) -> Option<()> {
        self.check_block(p, m, code, cyclic, Value::Word)
    }

    fn check_block<'a>(
        &mut self,
        p: &Program,
        m: &'a Method,
        code: &'a [Step],
        cyclic: bool,
        expected: Value<'a>,
    ) -> Option<()> {
        use Value::*;
        let base = self.assigned.len();
        let mut stack = Vec::new();
        let mut steps = code.iter();
        while let Some(step) = steps.next() {
            let result = match step {
                Step::Get(i) => {
                    let t = m.locals.get(*i as usize)?;
                    if ordinary(t) {
                        Word
                    } else if row(t) && self.assigned.contains(i) {
                        Array(t)
                    } else {
                        return None;
                    }
                }
                Step::Set(i) => {
                    let t = m.locals.get(*i as usize)?;
                    let value: Value = stack.pop()?;
                    if !value.fits(t) {
                        return None;
                    }
                    if row(t) {
                        self.assigned.push(*i);
                    }
                    continue;
                }
                Step::Call(c) => {
                    let start = stack.len().checked_sub(c.args.len())?;
                    let v = self.call(c, &stack[start..], cyclic, &mut steps)?;
                    stack.truncate(start);
                    v
                }
                Step::Invoke(name) => {
                    let sig = &p.defs.functions[name];
                    if !self.root || sig.public || !sig.args.iter().any(|(_, t)| row(t)) {
                        return None;
                    }
                    for (_, t) in sig.args.iter().rev() {
                        if !stack.pop()?.fits(t) {
                            return None;
                        }
                    }
                    Word
                }
                Step::Drop => {
                    stack.pop()?;
                    continue;
                }
                Step::If(a, b) if stack.pop()? == Word => {
                    self.block(p, m, a, cyclic)?;
                    self.block(p, m, b, cyclic)?;
                    Word
                }
                Step::Block(inner) => {
                    self.block(p, m, inner, cyclic)?;
                    Word
                }
                Step::Bounded(test, body, _) => {
                    self.block(p, m, test, true)?;
                    self.block(p, m, body, true)?;
                    Word
                }
                Step::Return if self.space.output.is_some() => return None,
                Step::Return | Step::Leave(_) if stack.last() == Some(&Word) => {
                    // A break carries its own word. Generated iterator
                    // bodies can have an unreachable trailing Void. Scan
                    // the suffix separately, including every allocation.
                    if !steps.as_slice().is_empty() {
                        stack.clear();
                    }
                    continue;
                }
                _ => return None,
            };
            stack.push(result);
        }
        self.assigned.truncate(base);
        (stack == [expected]).then_some(())
    }

    fn inspect(p: &Program, m: &Method, shared: bool) -> Option<Space> {
        let sig = &p.defs.functions[&m.name];
        let exit = if shared { None } else { output::vector(m, sig) };
        let mut f = Self {
            // A terminal vector must come from an entirely local array.
            // Keep the normal root-only effects out of this narrower plan.
            root: sig.public && exit.is_none(),
            ..Self::default()
        };
        if exit.is_none() && !ordinary(&sig.ret) || !sig.public && (!shared || !immediate(&sig.ret))
        {
            return None;
        }
        for (i, (_, t)) in sig.args.iter().enumerate() {
            if m.locals.get(i) != Some(t) {
                return None;
            }
            if !sig.public && row(t) {
                f.assigned.push(i as u32);
            } else if !ordinary(t) {
                return None;
            }
        }
        if let Some(v) = exit {
            f.space.output = Some(v.result.clone());
            f.check_block(p, m, v.prefix, false, Value::Array(v.array))?;
        } else {
            f.block(p, m, &m.code, false)?;
        }
        // A lone access can keep the compact SDK adapter. Do not change
        // representation for a function with no fixed inputs or storage.
        if !shared && f.reads < 2 || sig.public && f.space.bytes == 0 {
            return None;
        }
        f.space.enabled = true;
        f.space.fixed = true;
        Some(f.space)
    }
}

// Preserve the specialized array layout when it already handles repeated
// reads. This avoids copying sorted rows through the general buffer plan.
pub(super) fn handles_reads(p: &Program, m: &Method) -> bool {
    Frame::inspect(p, m, false).is_some()
}

// An immutable local initialized by a vector pack has the exact declared
// extent even inside a method containing dynamic, checked views. Require
// one top-level assignment, no earlier read and no reassignment in any
// block or loop. A variable-length projection is never a constructor.
pub(super) fn snapshots(m: &Method) -> BTreeMap<u32, Ty> {
    fn visit(
        code: &Code,
        root: bool,
        locals: &[Ty],
        seen: &mut BTreeSet<u32>,
        rows: &mut BTreeMap<u32, Ty>,
    ) {
        for (at, step) in code.iter().enumerate() {
            match step {
                Step::Get(i) => {
                    seen.insert(*i);
                }
                Step::Set(i) => {
                    if !seen.insert(*i) || !root {
                        rows.remove(i);
                        continue;
                    }
                    let [.., Step::Call(pack), Step::Call(view)] = &code[..at] else {
                        continue;
                    };
                    let Ty::Array(t, n) = &view.ret else { continue };
                    if row(&view.ret)
                        && locals.get(*i as usize) == Some(&view.ret)
                        && view.op == Op::Representation
                        && view.args == std::slice::from_ref(&pack.ret)
                        && matches!(&pack.ret, Ty::Vec(elem) if elem==t)
                        && matches!(&pack.op, Op::Pack(keys) if keys.is_empty())
                        && pack.args.len() == *n as usize
                        && pack.args.iter().all(|x| x == t.as_ref())
                    {
                        rows.insert(*i, view.ret.clone());
                    }
                }
                Step::Block(inner) => visit(inner, false, locals, seen, rows),
                Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                    visit(a, false, locals, seen, rows);
                    visit(b, false, locals, seen, rows);
                }
                _ => {}
            }
        }
    }

    let mut rows = BTreeMap::new();
    visit(&m.code, true, &m.locals, &mut BTreeSet::new(), &mut rows);
    rows
}

impl Space {
    // The fixed plan establishes exact static lengths across private
    // calls. Otherwise use only a direct read of a certified local.
    // Wrap the descriptor to recover the aligned low word
    // (byte address), never its high length. The entire n*8-byte region
    // is reserved before emission, so the last byte read, at 8*i + 7,
    // lies in that region. The Wasm offset is added without i32 wrap.
    pub(in super::super) fn literal_read<'a>(
        &self,
        owner: Option<&Step>,
        literal: &Call,
        next: Option<&'a Step>,
    ) -> Option<(&'a Call, w::MemArg)> {
        if !self.enabled || !literal.args.is_empty() || literal.ret != Ty::U32 {
            return None;
        }
        let (Op::Literal(text), Some(Step::Call(read))) = (&literal.op, next) else {
            return None;
        };
        let (Op::Host(name), [array @ Ty::Array(t, n), Ty::U32]) = (&read.op, read.args.as_slice())
        else {
            return None;
        };
        if !self.fixed && !matches!(owner, Some(Step::Get(i)) if self.snapshots.get(i)==Some(array))
        {
            return None;
        }
        let index = text.parse::<u32>().ok()?;
        if name != "vec_get" || !row(array) || *n > 65536 / 8 || read.ret != **t || index >= *n {
            return None;
        }
        Some((
            read,
            w::MemArg {
                offset: u64::from(index) * 8,
                ..WORD
            },
        ))
    }

    pub(in super::super) fn plans(p: &Program) -> Vec<Self> {
        let (edges, observers) = p.handle_graph();
        // An internal caller could observe later host handle identities.
        // Change the tuple allocation only in an isolated export.
        let mut spaces: Vec<_> = p
            .methods
            .iter()
            .enumerate()
            .map(|(id, m)| {
                if edges[id].is_empty() {
                    Self::isolated(p, m)
                } else {
                    Self::plan(p, m)
                }
            })
            .collect();
        let mut visited = vec![false; p.methods.len()];
        let mut leaves = Vec::new();
        let mut bases = BTreeMap::<usize, usize>::new();
        for seed in 0..p.methods.len() {
            if visited[seed] || (edges[seed].is_empty() && spaces[seed].enabled && !observers[seed])
            {
                continue;
            }
            let mut component = vec![seed];
            visited[seed] = true;
            let mut i = 0;
            while i < component.len() {
                for &next in &edges[component[i]] {
                    if !visited[next] {
                        component.push(next);
                        visited[next] = true;
                    }
                }
                i += 1;
            }
            // A caller that reads raw SDK handles can observe even a
            // private leaf replacing an allocation with a local copy.
            if component.iter().any(|&id| observers[id]) {
                for id in component {
                    spaces[id] = Self {
                        observes_handles: true,
                        ..Self::default()
                    };
                }
                continue;
            }
            let Some(mut proposed) = component
                .iter()
                .map(|&id| Frame::inspect(p, &p.methods[id], component.len() > 1))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            // Two non-overlapping regions suffice. Leaves never nest and
            // no reference to a leaf allocation survives a return.
            let mut root = 0;
            let mut leaf = 0;
            for (&id, plan) in component.iter().zip(&proposed) {
                if p.defs.functions[&p.methods[id].name].public {
                    root = root.max(plan.bytes);
                } else {
                    leaf = leaf.max(plan.bytes);
                }
            }
            if root + leaf > 65536 {
                continue;
            }
            for (&id, plan) in component.iter().zip(&mut proposed) {
                if !p.defs.functions[&p.methods[id].name].public {
                    let base = bases.entry(plan.bytes).or_default();
                    *base = (*base).max(root);
                    leaves.push(id);
                }
                spaces[id] = std::mem::take(plan);
            }
        }
        // Distinct call components never share a live frame. Place
        // equally sized leaves after the largest root among their
        // components so identical helpers use identical addresses.
        // That root already fitted with this size, and the new base
        // never moves a leaf into the storage of its own caller.
        for id in leaves {
            let plan = &mut spaces[id];
            let base = bases[&plan.bytes];
            for (offset, _) in &mut plan.offsets {
                *offset += base;
            }
            plan.bytes += base;
        }
        spaces
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/fixed_arrays.rs"]
mod tests;
