//! Some modules pay six separate instantiation charges just for the
//! large-integer path, muxed addresses and constant strings. Share the
//! four XDR byte operations across these fixed layouts. Small integers
//! and ordinary addresses retain their existing direct paths.
mod numeric;
mod wide;
mod writes;
pub(super) use numeric::eligible as numeric_eligible;
pub(super) use wide::eligible as wide_eligible;
pub(super) use writes::Writes;

use super::*;
use adapters::u32val;
use stellar_xdr::{Limits, ScAddressType, ScVal, ScValType, WriteXdr};
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S};

// Store one muxed ScVal or a scalar at 0..48 and the most recent muxed
// handle and id at 48..64. Two (handle, big-endian i128) slots follow.
const FIRST: usize = 64;
pub(super) const READ_BUFFER: usize = 2 * 24;
pub(super) const WIDE_BUFFER: usize = 2 * 40;
pub(super) const WIDE_SHARED_BUFFER: usize = FIRST + WIDE_BUFFER;
pub(super) const BUFFER: usize = FIRST + READ_BUFFER;

const REPLACED: [&str; 6] = [
    "obj_from_i128_pieces",
    "obj_to_i128_lo64",
    "obj_to_i128_hi64",
    "get_id_from_muxed_address",
    "get_address_from_muxed_address",
    "string_new_from_linear_memory",
];

// Check actual host calls, not nominal source types. Preserve all explicit
// imports and leave linear-memory observers, extra-wide constants and
// arbitrary uses of object functions on the ordinary path.
pub(super) fn eligible(
    pool: &Pool,
    layout: &Layout,
    adapters: &[Adapter],
    spaces: &[linear::Space],
    total: usize,
) -> bool {
    if !REPLACED.iter().all(|name| pool.hosts.contains(name))
        || spaces.iter().any(|s| s.observes_handles)
    {
        return false;
    }
    let mut required = total + BUFFER;
    for (helper, body) in layout.helpers.iter().zip(adapters) {
        for (pc, op) in body.ops.iter().enumerate() {
            let I::Call(id) = op else { continue };
            if body.checks.binary_search_by_key(&pc, |&(at, _)| at).is_ok() {
                continue;
            }
            let host = pool.hosts[*id as usize];
            if !REPLACED.contains(&host) {
                continue;
            }
            match (host, helper) {
                ("obj_from_i128_pieces", Helper::Pack(Ty::I128))
                | ("obj_to_i128_lo64", Helper::Word(Ty::I128, 0))
                | ("obj_to_i128_hi64", Helper::Word(Ty::I128, 1)) => {}
                (
                    "string_new_from_linear_memory",
                    Helper::Typed(Call {
                        op: Op::Data(bytes),
                        ret: Ty::String,
                        ..
                    }),
                ) => {
                    // A following scratch region may also require alignment.
                    required += 8 + bytes.len().next_multiple_of(8);
                }
                (
                    "get_id_from_muxed_address",
                    Helper::Typed(Call {
                        op: Op::Host(_),
                        args,
                        ret: Ty::Option(t),
                    }),
                ) if args == &[Ty::MuxedAddress] && **t == Ty::U64 => {}
                (
                    "get_address_from_muxed_address",
                    Helper::Typed(Call {
                        op: Op::Host(_),
                        args,
                        ret: Ty::Address,
                    }),
                ) if args == &[Ty::MuxedAddress] => {}
                _ => return false,
            }
        }
    }
    required <= 65536
}

fn at(offset: u64) -> w::MemArg {
    w::MemArg {
        memory_index: 0,
        align: 0,
        offset,
    }
}

impl Body<'_> {
    fn copy_xdr(&mut self, source: usize, dest: usize, len: I<'static>) {
        self.host("serialize_to_bytes");
        self.ops(&[K(u32val(source)), K(u32val(dest)), len]);
        self.host("bytes_copy_to_linear_memory");
        self.ops(&[I::Drop]);
    }

    fn read_xdr(&mut self, start: usize, length: usize) {
        self.ops(&[K(u32val(start)), K(u32val(length))]);
        self.host("bytes_new_from_linear_memory");
        self.host("deserialize_from_bytes");
    }

    fn discriminant(&mut self, offset: i32, tag: i32) {
        self.ops(&[P(offset), P(tag.swap_bytes()), I::I32Store(at(0))]);
    }

    pub(super) fn string_literal(&mut self, bytes: &[u8]) {
        let value = ScVal::String(bytes.to_vec().try_into().unwrap());
        let encoded = value.to_xdr(Limits::none()).unwrap();
        let offset = self.intern_bytes(&encoded);
        self.read_xdr(offset, encoded.len());
    }

    // Swap neighboring bytes and halfwords, then exchange the 32-bit halves.
    // The masks operate on bits so signed high words need no special case.
    fn big_endian(&mut self, slot: u32) {
        for n in [8, 16] {
            let mask = K((u64::MAX / ((1u64 << n) + 1)) as i64);
            self.ops(&[
                G(slot),
                mask.clone(),
                I::I64And,
                K(n),
                I::I64Shl,
                G(slot),
                K(n),
                I::I64ShrU,
                mask,
                I::I64And,
                I::I64Or,
                S(slot),
            ]);
        }
        self.ops(&[G(slot), K(32), I::I64Rotl]);
    }

    fn cached_payload(&mut self, base: usize, length: I<'static>) {
        // Most comparisons and arithmetic alternate between two objects.
        // Their full handle words identify immutable values in this frame.
        // Zero cannot be a valid object. Copy the full payload on each miss.
        let first = P(base as i32);
        let stride = if self.imports.wide_reads {
            WIDE_BUFFER / 2
        } else {
            READ_BUFFER / 2
        };
        let second = P((base + stride) as i32);
        self.ops(&[
            second.clone(),
            I::I64Load(at(0)),
            I::I64Eq,
            I::If(Block::Result(w::ValType::I32)),
            second.clone(),
            I::Else,
            G(0),
            first.clone(),
            I::I64Load(at(0)),
            I::I64Ne,
            I::If(Block::Empty),
            second,
            first.clone(),
            P(stride as i32),
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
            first.clone(),
            G(0),
            I::I64Store(at(0)),
            G(0),
        ]);
        self.copy_xdr(4, base + 8, length);
        self.ops(&[I::End, first, I::End]);
    }

    pub(super) fn read_i128_limb(&mut self, part: usize) {
        self.cached_payload(FIRST, K(u32val(16)));
        self.ops(&[I::I64Load(at(if part == 0 { 16 } else { 8 })), S(0)]);
        self.big_endian(0);
    }

    pub(super) fn write_i128(&mut self) {
        self.write_number(&Ty::I128);
    }

    pub(super) fn muxed_id(&mut self) {
        // SDK code often requests the address and id in separate helpers.
        // Check the entire object handle before reusing the copied id.
        self.ops(&[
            P(48),
            I::I64Load(at(0)),
            I::I64Eq,
            I::If(Block::Empty),
            P(4),
            P(56),
            I::I64Load(at(0)),
            I::I64Store(at(0)),
            I::Else,
            G(0),
        ]);
        self.copy_xdr(4, 0, K(u32val(12)));
        self.ops(&[
            I::End,
            P(4),
            I::I32Load8U(at(0)),
            I::I32Eqz,
            I::If(Block::Result(I64)),
            P(4),
            I::I64Load(at(0)),
            S(0),
        ]);
        self.big_endian(0);
        self.ops(&[
            K(8),
            I::I64Shl,
            K(Ty::U64.tag().unwrap()),
            I::I64Or,
            I::Else,
        ]);
        self.discriminant(0, ScValType::U64 as i32);
        self.read_xdr(0, 12);
        self.ops(&[I::End]);
    }

    pub(super) fn muxed_address(&mut self) {
        self.copy_xdr(0, 0, K(u32val(48)));
        self.ops(&[
            P(48),
            G(0),
            I::I64Store(at(0)),
            P(56),
            P(8),
            I::I64Load(at(0)),
            I::I64Store(at(0)),
        ]);
        // The typed muxed-object check admits only these two arms. In
        // either case leave the 32-byte key untouched at offset 16.
        self.ops(&[
            P(4),
            I::I32Load(at(0)),
            P((ScAddressType::MuxedAccount as i32).swap_bytes()),
            I::I32Eq,
            I::If(Block::Result(I64)),
        ]);
        self.discriminant(4, ScValType::Address as i32);
        self.ops(&[P(8), K(0), I::I64Store(at(0))]); // Account and Ed25519
        self.read_xdr(4, 44);
        self.ops(&[I::Else]);
        self.discriminant(8, ScValType::Address as i32);
        self.discriminant(12, ScAddressType::Contract as i32);
        self.read_xdr(8, 40);
        self.ops(&[I::End]);
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/xdr.rs"]
mod tests;
