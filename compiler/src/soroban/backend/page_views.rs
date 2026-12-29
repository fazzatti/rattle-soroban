//! A closed storage view can retain the immutable SDK map instead of a
//! pointer to decoded fields. The ordinary record planner has already
//! proved that consumers see only the checked members.
use super::*;
use soroban_env_common::Symbol;
use I::{I64Const as K, LocalGet as G};

fn fields<'a>(defs: &'a Defs, ty: &Ty) -> Option<&'a Fields> {
    let Ty::Named(name) = ty else { return None };
    let Some(Data::Struct(fields)) = defs.types.get(name) else {
        return None;
    };
    // Missing sparse entries decode as Void. Only use map_get when every
    // field rejects Void, preserves its word and has an immediate symbol.
    // Keep the canonical query order and uniqueness required by sparse unpack.
    (!defs.names.local_records.contains(name)
        && (1..=4).contains(&fields.len())
        && fields.windows(2).all(|w| w[0].0 < w[1].0)
        && fields.iter().all(|(key, member)| {
            !key.is_empty()
                && Symbol::try_from_small_str(key).is_ok()
                && matches!(
                    member,
                    Ty::Bool
                        | Ty::U32
                        | Ty::I32
                        | Ty::U64
                        | Ty::I64
                        | Ty::U128
                        | Ty::I128
                        | Ty::Address
                        | Ty::String
                )
        }))
    .then_some(fields)
}

fn lookup(c: &Call) -> Option<&Ty> {
    match (&c.op, &c.ret) {
        (Op::Storage(_, method), Ty::Option(ty)) if method == "lookup" => Some(ty),
        _ => None,
    }
}

fn carries(t: &Ty, ty: &Ty) -> bool {
    t == ty || matches!(t, Ty::Option(inner) if inner.as_ref() == ty)
}

pub(super) fn eligible(layout: &Layout, defs: &Defs) -> BTreeSet<Ty> {
    // A buffered Field adapter can be shared by several methods. They must
    // agree on one representation, even for an eager fallback constructed
    // by a different loader. Ordinary wire Pack adapters remain independent.
    let mut views = BTreeSet::new();
    for helper in &layout.helpers {
        let Helper::Buffer(c) = helper else { continue };
        if let Some(ty) = lookup(c) {
            views.insert(ty.clone());
        }
    }
    views.retain(|ty| {
        let Some(members) = fields(defs, ty) else {
            return false;
        };
        layout.helpers.iter().all(|helper| {
            let Helper::Buffer(c) = helper else {
                return true;
            };
            if carries(&c.ret, ty) && lookup(c) != Some(ty) {
                return false;
            }
            !c.args.iter().any(|t| carries(t, ty))
                || matches!(&c.op, Op::Field(key) if c.args == std::slice::from_ref(ty)
                    && members.iter().any(|(k, t)| k == key && t == &c.ret))
        })
    });
    views
}

impl Body<'_> {
    fn short_map_call(&mut self, id: u32, key: &str, op: &str) {
        let symbol = Symbol::try_from_small_str(key).unwrap();
        self.ops(&[G(id), K(symbol.to_val().get_payload() as i64)]);
        self.host(op);
    }

    pub(super) fn checked_map_view(&mut self, id: u32, ty: &Ty) {
        // The storage adapter checked the map tag. Even a zero-length
        // sparse query traverses all extra keys and rejects non-symbols.
        // Both empty ranges start at zero, valid even on a zero-page VM.
        let zero = adapters::u32val(0);
        self.ops(&[G(id), K(zero), K(zero), K(zero)]);
        self.host("sparse_map_unpack_to_linear_memory");
        self.ops(&[I::Drop]);
        // A missing required field would decode as Void and trap in its
        // tag check. Trap in the guest before map_get can raise a different
        // host error. Check in field order, including unprojected members.
        for (key, member) in fields(self.defs, ty).unwrap() {
            self.short_map_call(id, key, "map_has");
            self.ops(&[I::I64Eqz]);
            self.trap_if();
            self.short_map_call(id, key, "map_get");
            self.check_member(member);
            self.ops(&[I::Drop]);
        }
        self.ops(&[G(id)]);
    }

    pub(super) fn map_view_field(&mut self, key: &str) {
        // The validated map is immutable. Presence was proved at the read.
        self.short_map_call(0, key, "map_get");
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/page_views.rs"]
mod tests;
