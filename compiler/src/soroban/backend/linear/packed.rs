//! One checked newtype or two immediate scalar lanes fit in a private
//! Wasm word. Copies and private calls can share this representation only
//! when every constructor and projection in their component agrees.
use super::*;
mod defaults;
mod singleton;

fn scalar(t: &Ty) -> bool {
    matches!(t, Ty::Bool | Ty::U32 | Ty::I32)
}

struct Pair {
    fields: [Ty; 2],
    names: Option<[String; 2]>,
    empty: Option<u32>,
}

impl Pair {
    fn of(defs: &Defs, ty: &Ty) -> Option<Self> {
        let mut names = None;
        let mut empty = None;
        let fields = match ty {
            Ty::Tuple(items) => {
                let [a, b] = items.as_slice() else {
                    return None;
                };
                [a.clone(), b.clone()]
            }
            Ty::LocalResult(ok, err) if ok == err => [Ty::Bool, (**ok).clone()],
            Ty::LocalRecord(n) if defs.tagged_record(n) => return None,
            Ty::LocalRecord(_) | Ty::GenericRecord(_) => {
                let (items, named) = defs.record_fields(ty)?;
                let [(a, x), (b, y)] = items.as_slice() else {
                    return None;
                };
                names = named.then(|| [a.clone(), b.clone()]);
                [x.clone(), y.clone()]
            }
            Ty::LocalEnum(_) | Ty::GenericEnum(_) => {
                let mut payload = None;
                for case in defs.enum_layout(ty)?.cases.values() {
                    match case.fields.as_slice() {
                        [] if empty.is_none() => empty = Some(case.tag),
                        [(_, field)] => {
                            let t = field.value()?;
                            if payload.is_some_and(|other| other != t) {
                                return None;
                            }
                            payload = Some(t);
                        }
                        _ => return None,
                    }
                }
                [Ty::U32, payload?.clone()]
            }
            _ => return None,
        };
        fields.iter().all(scalar).then_some(Self {
            fields,
            names,
            empty,
        })
    }

    fn index(&self, key: &str) -> Option<usize> {
        match &self.names {
            Some(names) => names.iter().position(|s| s == key),
            None => ["0", "1"].iter().position(|s| *s == key),
        }
    }

    // Keep evaluation order. Only reads of the resulting parameters may
    // swap for a record literal written in reverse declaration order.
    fn order(&self, keys: &[String]) -> Option<[usize; 2]> {
        match (&self.names, keys) {
            (None, []) => Some([0, 1]),
            (Some([a, b]), [x, y]) if a == x && b == y => Some([0, 1]),
            (Some([a, b]), [x, y]) if a == y && b == x => Some([1, 0]),
            _ => None,
        }
    }

    fn accepts(&self, ty: &Ty, c: &Call) -> bool {
        match &c.op {
            Op::Pack(keys) if c.ret == *ty => self.order(keys).is_some_and(|[a, b]| {
                (self.empty.is_some() && c.args == [Ty::U32])
                    || (c.args.len() == 2
                        && c.args[a] == self.fields[0]
                        && c.args[b] == self.fields[1])
            }),
            Op::Field(key) if c.args == std::slice::from_ref(ty) => {
                self.index(key).is_some_and(|i| c.ret == self.fields[i])
            }
            _ => false,
        }
    }
}

enum Word {
    Single { key: String, field: Ty, named: bool },
    Pair(Pair),
}

impl Word {
    fn of(defs: &Defs, ty: &Ty) -> Option<Self> {
        if let Ty::LocalRecord(n) = ty {
            if defs.tagged_record(n) {
                return None;
            }
            let (fields, named) = defs.record_fields(ty)?;
            if let [(key, t)] = fields.as_slice() {
                return scalar(t).then(|| Self::Single {
                    key: key.clone(),
                    field: t.clone(),
                    named,
                });
            }
        }
        Pair::of(defs, ty).map(Self::Pair)
    }

    fn accepts(&self, ty: &Ty, c: &Call) -> bool {
        match self {
            Self::Pair(p) => p.accepts(ty, c),
            Self::Single { key, field, named } => match &c.op {
                Op::Pack(keys) => {
                    c.ret == *ty
                        && c.args == std::slice::from_ref(field)
                        && if *named {
                            keys == std::slice::from_ref(key)
                        } else {
                            keys.is_empty()
                        }
                }
                Op::Field(k) => k == key && c.args == std::slice::from_ref(ty) && c.ret == *field,
                _ => false,
            },
        }
    }
}

// A wire record containing only scalars is disjoint from every candidate.
// Leave its SDK representation intact, even when returned beside a scalar.
fn wire_record(defs: &Defs, t: &Ty) -> bool {
    matches!(t, Ty::Named(_))
        && defs
            .record_fields(t)
            .is_some_and(|(fields, _)| fields.iter().all(|(_, t)| scalar(t)))
}

// No pair may hide in an option, array, SDK container, nested record or
// another pair. In particular a packed word can equal the Void sentinel.
fn plain(defs: &Defs, t: &Ty) -> bool {
    match t {
        // A separate SDK u64 (including a search result before decoding)
        // cannot contain a private pair. It still cannot be a packed lane.
        Ty::Void | Ty::Bool | Ty::U32 | Ty::I32 | Ty::U64 => true,
        Ty::Option(v) | Ty::Array(v, _) | Ty::Slice(v, _) | Ty::Vec(v) => scalar(v),
        Ty::Named(_) => wire_record(defs, t),
        Ty::Tuple(items) => items
            .iter()
            .all(|t| scalar(t) || wire_record(defs, t) || matches!(t,Ty::Option(v) if scalar(v))),
        _ => Word::of(defs, t).is_some(),
    }
}

fn collect<'a>(code: &'a [Step], calls: &mut Vec<&'a Call>) {
    for step in code {
        match step {
            Step::Call(c) => calls.push(c),
            Step::Block(block) => collect(block, calls),
            Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                collect(a, calls);
                collect(b, calls);
            }
            _ => {}
        }
    }
}

fn plan(p: &Program, component: &[usize], spaces: &mut [Space]) {
    let defs = &p.defs;
    let mut calls = Vec::new();
    let mut public = BTreeSet::new();
    for &id in component {
        let m = &p.methods[id];
        let sig = &defs.functions[&m.name];
        let space = &mut spaces[id];
        if space.observes_handles
            || space.enabled
            || !space.records.is_empty()
            || !space.prepared.is_empty()
            || !space.offsets.is_empty()
        {
            return;
        }
        if component.len() == 1 && sig.public {
            if let Some(calls) = singleton::candidate(m, sig) {
                space.packed.extend(calls);
                return;
            }
        }
        if !m.locals.iter().all(|t| plain(defs, t)) {
            return;
        }
        for t in sig.args.iter().map(|(_, t)| t).chain([&sig.ret]) {
            if !plain(defs, t) {
                return;
            }
            if sig.public {
                public.insert(t);
            }
        }
        collect(&m.code, &mut calls);
    }
    let mut candidates = BTreeMap::new();
    for &c in &calls {
        if !plain(defs, &c.ret) || !c.args.iter().all(|t| plain(defs, t)) {
            return;
        }
        if matches!(c.op, Op::Pack(_)) && !public.contains(&c.ret) {
            if let Some(word) = Word::of(defs, &c.ret) {
                candidates.insert(&c.ret, word);
            }
        }
    }
    // A direct transfer, comparison, host use, cast or unknown producer
    // pins the old representation for this entire type in every caller.
    'candidate: for (ty, word) in candidates {
        let mut selected = BTreeSet::new();
        let mut projected = false;
        for &c in &calls {
            if c.ret == *ty || c.args.contains(ty) {
                if !word.accepts(ty, c) {
                    continue 'candidate;
                }
                projected |= matches!(c.op, Op::Field(_));
                selected.insert(c.clone());
            }
        }
        if projected {
            for &id in component {
                spaces[id].packed.extend(selected.iter().cloned());
            }
        }
    }
}

impl Space {
    pub(in super::super) fn plan_packed(p: &Program, spaces: &mut [Self]) {
        let (edges, _) = p.handle_graph();
        let mut seen = vec![false; edges.len()];
        for start in 0..edges.len() {
            if seen[start] {
                continue;
            }
            let mut component = vec![start];
            seen[start] = true;
            let mut i = 0;
            while i < component.len() {
                for &other in &edges[component[i]] {
                    if !seen[other] {
                        seen[other] = true;
                        component.push(other);
                    }
                }
                i += 1;
            }
            plan(p, &component, spaces);
        }
        super::ordinals::plan(p, spaces);
        defaults::plan(p, spaces);
    }
}

impl Body<'_> {
    pub(in super::super) fn packed(&mut self, c: &Call) -> Res<()> {
        if defaults::emit(self, c)
            || singleton::emit(self, c)
            || self.registered_result(c)
            || super::ordinals::emit(self, c)
        {
            return Ok(());
        }
        const LOW: i64 = u32::MAX as i64;
        if let Op::Pack(keys) = &c.op {
            // Only well-formed input words can discard their tags. This
            // also protects values computed inside private callees.
            for (i, t) in c.args.iter().enumerate() {
                self.check(i as u32, t);
            }
            let Word::Pair(pair) = Word::of(self.defs, &c.ret).unwrap() else {
                self.ops(&[G(0)]);
                return Ok(());
            };
            let [a, b] = pair.order(keys).unwrap();
            self.ops(&[G(a as u32)]);
            if pair.fields[0] != Ty::Bool {
                self.ops(&[K(32), I::I64ShrU]);
            }
            if c.args.len() == 2 {
                self.ops(&[G(b as u32)]);
                if pair.fields[1] == Ty::Bool {
                    self.ops(&[K(32), I::I64Shl]);
                } else {
                    self.ops(&[K(!LOW), I::I64And]);
                }
                self.ops(&[I::I64Or]);
            }
        } else if let Op::Field(key) = &c.op {
            let Word::Pair(pair) = Word::of(self.defs, &c.args[0]).unwrap() else {
                self.ops(&[G(0)]);
                return Ok(());
            };
            let first = pair.index(key).unwrap() == 0;
            if let (false, Some(empty)) = (first, pair.empty) {
                // Even a malformed projection cannot read a missing field.
                self.ops(&[G(0), I::I32WrapI64, I::I32Const(empty as i32), I::I32Eq]);
                self.trap_if();
            }
            self.ops(&[G(0)]);
            match (first, c.ret == Ty::Bool) {
                (true, true) => self.ops(&[K(LOW), I::I64And]),
                (false, true) => self.ops(&[K(32), I::I64ShrU]),
                (true, false) => self.ops(&[K(32), I::I64Shl]),
                (false, false) => self.ops(&[K(!LOW), I::I64And]),
            }
            if c.ret != Ty::Bool {
                self.ops(&[K(c.ret.tag().unwrap()), I::I64Or]);
            }
        } else {
            return Err("packed values require a constructor or field projection".into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/packed.rs"]
mod tests;
