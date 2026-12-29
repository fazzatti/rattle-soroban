//! Keep a public SDK struct's checked fields in the destination of the
//! original sparse unpack. A union with one such payload also retains its
//! checked tag. Only projections can consume these private descriptors.
use super::records::{contains, projection, touches, word, Uses};
use super::*;

// A Vec<Val> checks its vector tag only. Symbol checks either the small
// representation or the object tag. Both retain their original Val and
// reject the Void supplied by sparse unpack for a missing required member.
fn member(t: &Ty) -> bool {
    word(t) || matches!(t, Ty::String | Ty::Symbol) || matches!(t, Ty::Vec(v) if **v == Ty::Val)
}

fn shape<'a>(defs: &'a Defs, owner: &'a Ty) -> Option<(&'a Ty, &'a Fields)> {
    let Ty::Named(name) = owner else { return None };
    let mut record = owner;
    let mut data = defs.types.get(name)?;
    if let Data::Union(cases) = data {
        let mut payload = None;
        for case in cases.values() {
            match case.as_slice() {
                [] | [Ty::BytesN(_)] => {}
                [t] if member(t) => {}
                [t @ Ty::Named(n)] if payload.is_none() => payload = Some((t, defs.types.get(n)?)),
                _ => return None,
            }
        }
        (record, data) = payload?;
    }
    let Data::Struct(fields) = data else {
        return None;
    };
    (!fields.is_empty() && fields.iter().all(|(_, t)| member(t))).then_some((record, fields))
}

fn union_field(c: &Call, owner: &Ty, record: &Ty) -> bool {
    owner != record
        && c.args == std::slice::from_ref(owner)
        && matches!(&c.op, Op::Field(k)
            if (k == "0" && c.ret == Ty::Symbol) || (k == "1" && &c.ret == record))
}

pub(super) fn plan(
    defs: &Defs,
    method: &Method,
    uses: &Uses<'_>,
    keys: &BTreeSet<Ty>,
    space: &mut Space,
    cursor: &mut usize,
) {
    let sig = &defs.functions[&method.name];
    if !sig.public
        || !space.offsets.is_empty()
        || !sig.args.iter().any(|(_, ty)| matches!(ty, Ty::Named(_)))
    {
        return;
    }
    // Require the frontend's original public prologue in declaration order.
    // Its Check sites stay in place, after any deferred page initializer.
    for (i, (_, ty)) in sig.args.iter().enumerate() {
        if !matches!(method.code.get(3 * i..3 * i + 3),
            Some([Step::Get(a), Step::Call(c), Step::Set(b)]) if a == b && *a as usize == i
                && c.op == Op::Check && c.args == std::slice::from_ref(ty) && &c.ret == ty)
        {
            return;
        }
    }
    let (checks, body) = uses.calls.split_at(sig.args.len());
    let mut widths = BTreeMap::new();
    let mut calls = BTreeSet::new();
    for owner in sig.args.iter().map(|(_, ty)| ty).collect::<BTreeSet<_>>() {
        let Some((record, fields)) = shape(defs, owner) else {
            continue;
        };
        // All occurrences of a typed call share one adapter in this method.
        // Reject even one competing producer, escaping use or private ABI.
        let nested = owner != record;
        let escapes = |t: &Ty| contains(t, owner) || contains(t, record);
        let affected = body
            .iter()
            .copied()
            .filter(|c| touches(c, owner) || touches(c, record));
        if keys.contains(owner)
            || (nested && sig.args.iter().any(|(_, t)| contains(t, record)))
            || escapes(&sig.ret)
            || uses.invokes.iter().any(|&name| {
                let other = &defs.functions[name];
                escapes(&other.ret) || other.args.iter().any(|(_, t)| escapes(t))
            })
            || affected
                .clone()
                .any(|c| !projection(c, record, fields) && !union_field(c, owner, record))
        {
            continue;
        }
        widths.insert(owner, fields.len() + usize::from(nested));
        calls.extend(affected.cloned());
    }
    // Keep two arguments of the same type live independently. Reserve above
    // every other frame so a nested call cannot overwrite either snapshot.
    let mut next = *cursor;
    let mut slots = VecDeque::new();
    for &check in checks {
        if let Some(&words) = widths.get(&check.ret) {
            if words > 65536usize.saturating_sub(next) / 8 {
                return;
            }
            slots.push_back((next, words));
            next += 8 * words;
            calls.insert(check.clone());
        }
    }
    if !slots.is_empty() {
        space.records.extend(calls);
        space.offsets = slots;
        space.bytes = next;
        *cursor = next;
    }
}

impl Space {
    // The argument planner places these disjoint projections after all
    // immutable tables and other private bytes. A larger codec prefix
    // simply advances their hidden pointers at Space::relocate.
    pub(in crate::soroban::backend) fn relocatable_arguments(&self) -> bool {
        !self.in_globals
            && !self.offsets.is_empty()
            && self.records.iter().any(|c| matches!(c.op, Op::Check))
            && self
                .records
                .iter()
                .all(|c| matches!(c.op, Op::Check | Op::Field(_)))
    }
}

impl Body<'_> {
    pub(super) fn unpack_argument(&mut self, c: &Call) -> bool {
        let (Op::Check, Ty::Named(name)) = (&c.op, &c.ret) else {
            return false;
        };
        let ptr = c.args.len() as u32;
        if let Data::Union(cases) = &self.defs.types[name] {
            self.check_union(0, cases, Some(ptr));
            self.ops(&[G(ptr)]);
        } else {
            self.checked_argument_map(0, ptr, &c.ret);
        }
        true
    }

    fn checked_argument_map(&mut self, id: u32, ptr: u32, ty: &Ty) {
        // Match the outer MapObject check in the ordinary struct decoder.
        // unpack_view then checks every member, including unread fields,
        // before returning the private descriptor to the method.
        self.check(id, &Ty::Map(Box::new(Ty::Symbol), Box::new(Ty::Val)));
        self.unpack_view(id, ptr, ty);
    }

    // The first word is the checked symbol. Initialize the first payload
    // word to Void, which no admitted record can retain after validation.
    pub(in crate::soroban::backend) fn save_union_tag(&mut self, ptr: u32, tag: u32) {
        self.ops(&[
            G(ptr),
            I::I32WrapI64,
            G(tag),
            I::I64Store(WORD),
            G(ptr),
            I::I32WrapI64,
            K(2),
            I::I64Store(w::MemArg { offset: 8, ..WORD }),
        ]);
    }

    fn after_tag(&mut self, ptr: u32) {
        // Advance one aligned word and subtract one from the field count.
        self.ops(&[G(ptr), K(8 - (1 << 32)), I::I64Add]);
    }

    pub(in crate::soroban::backend) fn unpack_payload(&mut self, ptr: u32, ty: &Ty) {
        let (map, dest) = (self.temp(), self.temp());
        self.ops(&[S(map)]);
        self.after_tag(ptr);
        self.ops(&[S(dest)]);
        self.checked_argument_map(map, dest, ty);
        self.ops(&[I::Drop]);
    }

    pub(super) fn argument_union(&self, owner: &Ty) -> bool {
        self.layout
            .helpers
            .iter()
            .any(|h| matches!(h, Helper::Buffer(Call { op: Op::Check, ret, .. }) if ret == owner))
    }

    pub(super) fn argument_field(&mut self, key: &str) {
        self.ops(&[G(0), I::I32WrapI64]);
        if key == "0" {
            self.ops(&[I::I64Load(WORD)]);
        } else {
            self.ops(&[I::I64Load(w::MemArg { offset: 8, ..WORD }), K(2), I::I64Eq]);
            self.trap_if();
            self.after_tag(0);
        }
    }
}
