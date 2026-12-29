//! Vec::binary_search returns a raw u64. Its high word is the success
//! flag and its low word is the index. Keep both halves on the stack when
//! the SDK decoder consumes the complete result in one expression.
use super::*;
use I::{I64Const as K, LocalGet as G};

pub(super) const WIDTH: usize = 10;

#[derive(Clone, PartialEq)]
pub(super) struct Search {
    host: Call,
    pub(super) slot: u32,
    pack: Call,
    packed: bool,
}

// Keep the exact source operations for replay. Do not match an arbitrary
// shift, a wrapping shift, a different test, or an explicit host import.
fn decoder(slot: u32) -> [Step; WIDTH - 2] {
    let call = |op, args, ret| Step::Call(Call { op, args, ret });
    [
        Step::Set(slot),
        Step::Get(slot),
        call(Op::Literal("32".into()), vec![], Ty::U32),
        call(Op::Arithmetic(">>".into()), vec![Ty::U64, Ty::U32], Ty::U64),
        call(Op::Literal("1".into()), vec![], Ty::U64),
        call(
            Op::Arithmetic("==".into()),
            vec![Ty::U64, Ty::U64],
            Ty::Bool,
        ),
        Step::Get(slot),
        call(Op::IntCast, vec![Ty::U64], Ty::U32),
    ]
}

pub(super) fn detect(steps: &[Step], space: &linear::Space) -> Option<Box<Search>> {
    let [Step::Call(host), Step::Set(slot), ..] = steps else {
        return None;
    };
    if !matches!(&host.op, Op::Host(name) if name == "vec_binary_search")
        || space.observes_handles
        || !space.search_slots.contains(slot)
        || !matches!(host.args.as_slice(), [Ty::Vec(_), _])
        || host.ret != Ty::U64
        || steps.get(1..WIDTH - 1)? != decoder(*slot)
    {
        return None;
    }
    let Step::Call(pack) = steps.get(WIDTH - 1)? else {
        return None;
    };
    if !matches!(&pack.op, Op::Pack(keys) if keys.is_empty())
        || pack.args != [Ty::Bool, Ty::U32]
        || !matches!(&pack.ret, Ty::LocalResult(a,b) if **a == Ty::U32 && **b == Ty::U32)
        || space.buffered(pack)
    {
        return None;
    }
    Some(Box::new(Search {
        host: host.clone(),
        slot: *slot,
        pack: pack.clone(),
        packed: matches!(space.helper(pack), Helper::Packed(_)),
    }))
}

impl Search {
    pub(super) fn restore(&self, code: &mut Code, address: bool, predicate: bool) -> Res<&Call> {
        if address || predicate {
            return Err("incorrect vector search site".into());
        }
        code.push(Step::Call(self.host.clone()));
        code.extend(decoder(self.slot));
        Ok(&self.pack)
    }
}

impl Body<'_> {
    pub(super) fn binary_search(&mut self, search: &Search) {
        // Identical VecObject and Val arguments, one invocation, no
        // obj_from_u64 / obj_to_u64 round trip for the private word.
        self.ops(&[G(0), G(1)]);
        self.host("vec_binary_search");
        let raw = self.temp();
        self.ops(&[
            I::LocalTee(raw),
            K(32),
            I::I64ShrU,
            K(1),
            I::I64Eq,
            I::I64ExtendI32U,
            G(raw),
            K(32),
            I::I64Shl,
        ]);
        if search.packed {
            // The private pair uses the opposite lane order from the host.
            // Its true/false lane is already canonical after i64.eq.
            self.ops(&[I::I64Or]);
        } else {
            self.ops(&[K(4), I::I64Or]);
            self.helper(&search.pack);
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/search.rs"]
mod tests;
