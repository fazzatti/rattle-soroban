//! A wide reader already imports the two XDR read operations. Share
//! the reverse direction only when it also removes real import slots.
//! Keep the first 64 bytes independent of the two read-cache entries.
use super::*;
use crate::soroban::backend::integers::accessors;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(in crate::soroban::backend) struct Writes {
    numbers: u8,
    pub(in crate::soroban::backend) muxed: bool,
    pub(in crate::soroban::backend) symbols: bool,
}

const SCALARS: [Ty; 6] = [Ty::I128, Ty::U128, Ty::I256, Ty::U256, Ty::I64, Ty::U64];

impl Writes {
    pub(in crate::soroban::backend) const SYMBOLS: Self = Self {
        numbers: 0,
        muxed: false,
        symbols: true,
    };

    pub(in crate::soroban::backend) fn number(self, t: &Ty) -> bool {
        SCALARS
            .iter()
            .position(|s| s == t)
            .is_some_and(|id| self.numbers & (1 << id) != 0)
    }

    pub(in crate::soroban::backend) fn plan(
        pool: &Pool,
        layout: &Layout,
        bodies: &[Adapter],
    ) -> Option<Self> {
        // Called only after wide::eligible has excluded linear memory
        // observers and code that can inspect a relative object handle.
        let removable = |name: &str, accept: &dyn Fn(&Helper) -> bool| {
            let Some(index) = pool.hosts.iter().position(|&s| s == name) else {
                return false;
            };
            layout.helpers.iter().zip(bodies).all(|(helper, body)| {
                accept(helper)
                    || !body.ops.iter().enumerate().any(|(pc, op)| {
                        matches!(op, I::Call(id) if *id as usize == index)
                            && body
                                .checks
                                .binary_search_by_key(&pc, |&(at, _)| at)
                                .is_err()
                    })
            })
        };
        let mut numbers = 0_u8;
        for (id, t) in SCALARS.iter().enumerate() {
            // A direct literal or raw import still needs the original
            // constructor. Keep its fast writer for every use of that type.
            if removable(
                accessors(t).unwrap().0,
                &|h| matches!(h, Helper::Pack(ty) if ty == t),
            ) {
                numbers |= 1 << id;
            }
        }
        let muxed = removable(
            "get_address_from_muxed_address",
            &|h| matches!(h, Helper::Typed(Call { op: Op::Host(_), args, ret: Ty::Address }) if args == &[Ty::MuxedAddress]),
        ) && removable(
            "get_id_from_muxed_address",
            &|h| matches!(h, Helper::Typed(Call { op: Op::Host(_), args, ret: Ty::Option(t) }) if args == &[Ty::MuxedAddress] && **t == Ty::U64),
        );
        let symbols = pool.hosts.contains(&"symbol_new_from_linear_memory");
        let removed = numbers.count_ones() + 2 * u32::from(muxed) + u32::from(symbols);
        let added = u32::from(!pool.hosts.contains(&"bytes_new_from_linear_memory"))
            + u32::from(!pool.hosts.contains(&"deserialize_from_bytes"));
        (removed > added).then_some(Self {
            numbers,
            muxed,
            symbols,
        })
    }
}

impl Body<'_> {
    pub(in crate::soroban::backend) fn symbol_literal(&mut self, bytes: &[u8]) -> bool {
        // Invalid spellings must still reach the ordinary SDK constructor.
        // An immediate spelling is handled earlier without an object.
        if !(10..=32).contains(&bytes.len())
            || !bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            return false;
        }
        let value = ScVal::Symbol(bytes.to_vec().try_into().unwrap());
        let encoded = value.to_xdr(Limits::none()).unwrap();
        let offset = self.intern_bytes(&encoded);
        self.imports
            .symbols
            .insert((u32val(offset), u32val(encoded.len())));
        self.read_xdr(offset, encoded.len());
        true
    }

    pub(in crate::soroban::backend) fn write_number(&mut self, t: &Ty) {
        let discriminant = match t {
            Ty::I64 => ScValType::I64,
            Ty::U64 => ScValType::U64,
            Ty::I128 => ScValType::I128,
            Ty::U128 => ScValType::U128,
            Ty::I256 => ScValType::I256,
            Ty::U256 => ScValType::U256,
            _ => unreachable!(),
        };
        self.discriminant(0, discriminant as i32);
        let count = t.integer().unwrap().0 / 64;
        for i in 0..count {
            self.ops(&[P((4 + 8 * i) as i32)]);
            self.big_endian(count - 1 - i);
            self.ops(&[I::I64Store(at(0))]);
        }
        self.read_xdr(0, (4 + 8 * count) as usize);
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/xdr_writes.rs"]
mod tests;
