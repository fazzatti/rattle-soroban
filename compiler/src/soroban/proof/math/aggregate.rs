//! An eager record decoder visits every transmitted field. A wrapped
//! Ok(Val) field can encode an error its declaration cannot read back.
//! Keep that fact on semantic identities, independent of relative handles.
use super::*;

impl Execution<'_> {
    // Compare the outer representation only. A plain Vec can still be a
    // tuple struct or tagged union, and a Map can still be a named record.
    pub(super) fn aggregate_tag(&self, ty: &Ty) -> Option<i64> {
        use soroban_env_common::Tag;
        if let Ty::Named(name) = ty {
            match self.program.defs.types.get(name)? {
                Data::Struct(_) => return Some(Tag::MapObject as i64),
                Data::TupleStruct(_) | Data::Union(_) => return Some(Tag::VecObject as i64),
                // A repr(u32) enum is a bare U32Val, while
                // #[contracterror] variants use the SDK Error tag.
                Data::Enum(_, true) => return Ty::Error.tag(),
                Data::Enum(_, false) => return Ty::U32.tag(),
            }
        }
        ty.tag()
    }

    fn contains_reply(&self, ty: &Ty, seen: &mut BTreeSet<String>) -> bool {
        match ty {
            Ty::Result(_, err) if self.program.defs.forwards_val(ty) || self.sparse_result(ty) => {
                matches!(**err, Ty::Named(_))
            }
            Ty::Option(t) | Ty::Result(t, _) => self.contains_reply(t, seen),
            Ty::Tuple(items) => items.iter().any(|t| self.contains_reply(t, seen)),
            Ty::Named(name) if seen.insert(name.clone()) => match self.program.defs.types.get(name)
            {
                Some(Data::Struct(items) | Data::TupleStruct(items)) => {
                    items.iter().any(|(_, t)| self.contains_reply(t, seen))
                }
                Some(Data::Union(cases)) => cases
                    .values()
                    .flatten()
                    .any(|t| self.contains_reply(t, seen)),
                _ => false,
            },
            // SDK Vec and Map are lazy. Validation belongs to the read.
            _ => false,
        }
    }

    pub(super) fn recheck(&self, value: &Value) -> Option<Bool> {
        if !self.contains_reply(&value.ty, &mut BTreeSet::new()) {
            return None;
        }
        let valid = function(
            &format!("recheck_{:?}", value.ty),
            std::slice::from_ref(value),
        )
        .ne(0);
        Some(match &value.ty {
            Ty::Option(_) | Ty::Result(..)
                if !self.program.defs.forwards_val(&value.ty) && !self.sparse_result(&value.ty) =>
            {
                value.present().implies(valid)
            }
            _ => valid,
        })
    }

    pub(in super::super) fn assembled(
        &mut self,
        value: Value,
        children: &[Value],
        active: &Bool,
    ) -> Value {
        if let Some(valid) = self.recheck(&value) {
            // For an enum, only the active variant's arguments are present.
            let checks = children
                .iter()
                .filter_map(|v| self.recheck(v))
                .collect::<Vec<_>>();
            self.domain.push(active.implies(valid.eq(all(&checks))));
        }
        value
    }
}
