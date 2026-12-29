//! A typed value can have a cheaper physical representation if *all* its
//! producers and consumers agree. Keep the logical calls for Wasm replay.
//! No storage key, ledger value, public signature or host call takes a view.
use super::*;
mod enums;
mod pairs;

pub(super) fn word(t: &Ty) -> bool {
    matches!(
        t,
        Ty::Bool | Ty::U32 | Ty::I32 | Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128 | Ty::Address
    )
}

// These SDK members have a required, word-preserving decoder. In particular,
// an omitted field cannot become a valid Void. Leave nested conversions,
// optional fields, lazy containers and other representations on the SDK path.
fn flat<'a>(defs: &'a Defs, t: &Ty) -> Option<&'a Fields> {
    let Ty::Named(name) = t else { return None };
    let Data::Struct(fields) = defs.types.get(name)? else {
        return None;
    };
    // SDK String, like Address, retains its checked object handle. A view
    // must still validate its tag even when a reader selects another field.
    (!fields.is_empty() && fields.iter().all(|(_, t)| word(t) || *t == Ty::String))
        .then_some(fields)
}

#[derive(Default)]
pub(super) struct Uses<'a> {
    pub(super) calls: Vec<&'a Call>,
    pub(super) invokes: Vec<&'a str>,
    repeats: bool,
}

impl<'a> Uses<'a> {
    fn scan(&mut self, code: &'a Code) {
        for (i, step) in code.iter().enumerate() {
            match step {
                // fail_as gives a diverging expression the enclosing record
                // type. Only this exact constant-false guard cannot produce
                // a record. Leave both instructions in the code for replay.
                Step::Call(Call {
                    op: Op::Guard(Some(_), _),
                    args,
                    ret: Ty::Named(_),
                }) if args.as_slice() == [Ty::Bool]
                    && matches!(&code[..i], [.., Step::Call(Call {
                        op: Op::Literal(value), args, ret: Ty::Bool
                    })] if value == "0" && args.is_empty()) => {}
                // The frontend ends an exhaustive Rust match with a
                // typed assertion of false. It traps without producing
                // an enum. A dynamic assertion must still pin the type.
                Step::Call(Call {
                    op: Op::Assert,
                    args,
                    ret: Ty::LocalEnum(_) | Ty::GenericEnum(_),
                }) if args.as_slice() == [Ty::Bool]
                    && matches!(&code[..i], [.., Step::Call(Call {
                        op: Op::Literal(value), args, ret: Ty::Bool
                    })] if value == "0" && args.is_empty()) => {}
                Step::Call(c) => self.calls.push(c),
                Step::Invoke(id) => self.invokes.push(id),
                Step::Block(inner) => self.scan(inner),
                Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                    self.repeats |= !matches!(step, Step::If(..));
                    self.scan(a);
                    self.scan(b);
                }
                _ => {}
            }
        }
    }

    // Transparent loads and stores retain the representation. Every type
    // boundary, including a private invocation, must be accounted for.
    fn closed(
        &self,
        defs: &Defs,
        method: &Method,
        ty: &Ty,
        allow_return: bool,
        loader: Option<&str>,
    ) -> bool {
        let sig = &defs.functions[&method.name];
        !sig.args.iter().any(|(_, t)| contains(t, ty))
            && (!contains(&sig.ret, ty) || (allow_return && !sig.public && &sig.ret == ty))
            && self.invokes.iter().all(|&id| {
                let other = &defs.functions[id];
                !other.args.iter().any(|(_, t)| contains(t, ty))
                    && (!contains(&other.ret, ty) || Some(id) == loader)
            })
    }

    // An immutable tagged SDK key often gets built as a vector, only to
    // project its value into a second, identical vector for each ledger
    // access. Keep the payload word and let the storage adapter add the tag.
    fn keys(&self, defs: &Defs, method: &Method, space: &mut Space) {
        let mut seen = BTreeSet::new();
        for &pack in &self.calls {
            let (Op::Variant(tag), Ty::Named(name), [payload]) =
                (&pack.op, &pack.ret, pack.args.as_slice())
            else {
                continue;
            };
            if !seen.insert(name)
                || !matches!(defs.types.get(name),
                Some(Data::Union(tags)) if tags.get(tag) == Some(&pack.args))
                || !(word(payload)
                    // Both small and object symbols are immutable SDK
                    // words. Projecting the only field preserves even an
                    // object symbol's original handle and spelling.
                    || (*payload == Ty::Symbol && defs.no_user_conversions())
                    || flat(defs, payload).is_some()
                    || self.key_pair(defs, method, space, payload, &pack.ret))
                || !self.closed(defs, method, &pack.ret, false, None)
            {
                continue;
            }
            let project = Call {
                op: Op::Field("1".into()),
                args: vec![pack.ret.clone()],
                ret: payload.clone(),
            };
            if self.calls.contains(&&project)
                && self
                    .calls
                    .iter()
                    .all(|&c| c == pack || c == &project || !touches(c, &pack.ret))
            {
                space.records.extend([pack.clone(), project]);
            }
        }
    }
}

pub(super) fn contains(t: &Ty, ty: &Ty) -> bool {
    t == ty || matches!(t, Ty::Option(inner) if inner.as_ref() == ty)
}

pub(super) fn touches(c: &Call, ty: &Ty) -> bool {
    contains(&c.ret, ty) || c.args.iter().any(|t| contains(t, ty))
}

fn lookup(c: &Call) -> Option<&Ty> {
    match (&c.op, &c.ret) {
        (Op::Storage(_, method), Ty::Option(t)) if method == "lookup" => Some(t),
        (Op::Storage(_, method), t @ Ty::Tuple(_)) if method == "get" => Some(t),
        _ => None,
    }
}

// Only field projections may cross back to ordinary typed code. A return,
// conversion to Val, direct comparison, serialization, or storage of a
// whole record would expose the descriptor, so reject the entire plan.
pub(super) fn projection(c: &Call, ty: &Ty, fields: &Fields) -> bool {
    matches!(&c.op, Op::Field(key) if c.args == std::slice::from_ref(ty)
        && fields.iter().any(|(name, t)| name == key && t == &c.ret))
}

// A private descriptor is eight-byte aligned and denotes at least one
// field, so the ordinary Option sentinel (Void = 2) is unambiguous.
// Result::unwrap_or and other carriers must never introduce a host map.
fn optional(c: &Call, ty: &Ty) -> bool {
    let [Ty::Option(inner), tail @ ..] = c.args.as_slice() else {
        return false;
    };
    inner.as_ref() == ty
        && match c.op {
            Op::Or => tail == std::slice::from_ref(ty) && &c.ret == ty,
            Op::IsSome => tail.is_empty() && c.ret == Ty::Bool,
            Op::Unwrap => tail.is_empty() && &c.ret == ty,
            _ => false,
        }
}

struct Plan<'a> {
    program: &'a Program,
    uses: Vec<Uses<'a>>,
}

impl Plan<'_> {
    // Each loader activation has one distinct slot per physical producer,
    // including both arms of a branch and the eager unwrap_or argument.
    // Its immediate readers must finish with the result before that same
    // loader is reachable again. Reject loops, recursion and indirect
    // re-entry through any other call in a reader.
    fn readers(&self, id: usize, ty: &Ty, fields: &Fields) -> Option<Vec<usize>> {
        let p = self.program;
        let name = p.methods[id].name.as_str();
        let returns_view = p.defs.functions[name].ret == *ty;
        let mut reaches = BTreeSet::from([name]);
        let mut readers = Vec::new();
        loop {
            let before = reaches.len();
            for (m, u) in p.methods.iter().zip(&self.uses) {
                if u.invokes.iter().any(|n| reaches.contains(n)) {
                    reaches.insert(&m.name);
                }
            }
            if before == reaches.len() {
                break;
            }
        }
        for (i, u) in self.uses.iter().enumerate() {
            if i == id {
                if u.invokes.iter().any(|n| reaches.contains(n)) {
                    return None;
                }
            } else if returns_view && u.invokes.contains(&name) {
                if u.repeats
                    || u.invokes.iter().filter(|n| reaches.contains(**n)).count() != 1
                    || !u.closed(&p.defs, &p.methods[i], ty, false, Some(name))
                    || u.calls
                        .iter()
                        .any(|c| touches(c, ty) && !projection(c, ty, fields))
                {
                    return None;
                }
                readers.push(i);
            }
        }
        Some(readers)
    }

    fn plan(&self, id: usize, ty: &Ty, spaces: &mut [Space], cursor: &mut usize) -> Option<()> {
        let p = self.program;
        let m = &p.methods[id];
        let u = &self.uses[id];
        // Flat storage tuples have the same private word layout as
        // a checked record. Preserve numeric order even when projecting
        // just one field. Leave nested conversions and carriers alone.
        let members;
        let fields = if let Ty::Tuple(ts) = ty {
            if !(2..=4).contains(&ts.len())
                || !ts.iter().all(word)
                || !p.defs.no_user_conversions()
                || spaces[id].enabled
            {
                return None;
            }
            members = ts
                .iter()
                .enumerate()
                .map(|(i, t)| (i.to_string(), t.clone()))
                .collect::<Fields>();
            &members
        } else {
            flat(&p.defs, ty)?
        };
        if u.repeats || !spaces[id].offsets.is_empty() || !u.closed(&p.defs, m, ty, true, None) {
            return None;
        }
        let mut calls = BTreeSet::new();
        let mut allocations = 0;
        for &c in &u.calls {
            if !touches(c, ty) {
                continue;
            }
            if projection(c, ty, fields) {
                calls.insert(c.clone());
            } else if (lookup(c) == Some(ty) && !c.args.iter().any(|t| contains(t, ty)))
                || matches!(&c.op, Op::Pack(_) if &c.ret == ty)
            {
                allocations += 1;
                calls.insert(c.clone());
            } else if !optional(c, ty) {
                return None;
            }
        }
        let readers = self.readers(id, ty, fields)?;
        if matches!(ty, Ty::Tuple(_))
            && (readers.iter().any(|&i| spaces[i].enabled)
                || (!calls.iter().any(|c| projection(c, ty, fields)) && readers.is_empty()))
        {
            return None;
        }
        // Reserve above *every* existing method-local area. No reader,
        // sibling loader or nested host transfer may overwrite these words.
        let size = 8 * fields.len();
        if allocations > 65536usize.saturating_sub(*cursor) / size {
            return None;
        }
        for reader in readers {
            for &c in &self.uses[reader].calls {
                if projection(c, ty, fields) {
                    spaces[reader].records.insert(c.clone());
                }
            }
        }
        let space = &mut spaces[id];
        space.records.extend(calls);
        for _ in 0..allocations {
            space.offsets.push_back((*cursor, fields.len()));
            *cursor += size;
        }
        space.bytes = *cursor;
        Some(())
    }
}

impl Space {
    pub(in crate::soroban::backend) fn storage_tuple(c: &Call) -> bool {
        matches!(lookup(c), Some(Ty::Tuple(_)))
    }

    // Closed storage tuple views receive the same frame-relative hidden
    // pointer as input records. Their host unpack and member checks never
    // alias codec buffers reserved before the relocated frame.
    pub(in crate::soroban::backend) fn relocatable_tuple_reads(&self) -> bool {
        !self.in_globals
            && !self.enabled
            && !self.offsets.is_empty()
            && self.records.iter().any(Self::storage_tuple)
            && self
                .records
                .iter()
                .all(|c| Self::storage_tuple(c) || matches!(c.op, Op::Field(_)))
    }

    pub(in super::super) fn plan_records(p: &Program, spaces: &mut [Self]) {
        let plan = Plan {
            program: p,
            uses: p
                .methods
                .iter()
                .map(|m| {
                    let mut u = Uses::default();
                    u.scan(&m.code);
                    u
                })
                .collect(),
        };
        let mut cursor = spaces.iter().map(Self::bytes).max().unwrap_or(0);
        for (id, u) in plan.uses.iter().enumerate() {
            // The component guard includes raw memory imports and callers
            // that observe Soroban's relative object handles.
            if spaces[id].observes_handles {
                continue;
            }
            u.keys(&p.defs, &p.methods[id], &mut spaces[id]);
            for ty in u
                .calls
                .iter()
                .filter_map(|c| lookup(c))
                .collect::<BTreeSet<_>>()
            {
                plan.plan(id, ty, spaces, &mut cursor);
            }
            spaces[id].reuse_keys(&p.defs, &p.methods[id]);
        }
        plan.enums(spaces, &mut cursor);
        // Only external roots can own an argument frame. A Rust call to
        // a public method could otherwise overwrite a still-live argument.
        let invoked: BTreeSet<_> = plan
            .uses
            .iter()
            .flat_map(|u| u.invokes.iter().copied())
            .collect();
        // An existing buffered key projection uses the raw payload word.
        // Its typed adapter cannot also project a checked union frame.
        let keys = spaces
            .iter()
            .flat_map(|s| &s.records)
            .filter(|c| matches!(c.op, Op::Variant(_)))
            .map(|c| c.ret.clone())
            .collect();
        for ((method, uses), space) in p.methods.iter().zip(&plan.uses).zip(spaces) {
            if !space.observes_handles && !uses.repeats && !invoked.contains(method.name.as_str()) {
                super::arguments::plan(&p.defs, method, uses, &keys, space, &mut cursor);
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/storage_tuples.rs"]
mod storage_tuples;

#[cfg(test)]
#[path = "../../../../tests/internal/record_views.rs"]
mod tests;
