//! Match SDK 30's sparse struct decoding and dense serialization. Only
//! decoded values change shape. A typed map or vector stays lazy.
use super::{
    adapters::{accepts_every_word, u32val},
    *,
};
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S};

const WORD: w::MemArg = w::MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

#[derive(Clone, Copy)]
enum Destination {
    Scratch(usize),
    // The descriptor low word is the byte address. Its upper word is
    // the field count. Neither is a guest-provided Soroban value.
    Private(u32),
}

pub(super) fn field_order(fields: &[String]) -> Vec<u32> {
    let mut order: Vec<_> = (0..fields.len() as u32).collect();
    order.sort_unstable_by_key(|i| &fields[*i as usize]);
    order
}

fn needs_encoding(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Named(_)
            | Ty::Tuple(_)
            | Ty::Option(_)
            | Ty::Result(..)
            | Ty::Curve(Wrapper::Bls12381Fr | Wrapper::Bn254Fr)
    )
}

// Only admit decoders that neither rewrite a successful word nor use the
// shared transfer buffer. SDK collections check their outer tag lazily.
// A named record or tuple can recursively unpack over the current fields.
fn preserves_buffer(defs: &Defs, ty: &Ty) -> bool {
    match ty {
        Ty::Option(t) => preserves_buffer(defs, t),
        Ty::Result(t, e) => preserves_buffer(defs, t) && preserves_buffer(defs, e),
        Ty::Named(n) => matches!(defs.types.get(n), Some(Data::Enum(..))),
        Ty::Void
        | Ty::Bool
        | Ty::Val
        | Ty::Error
        | Ty::U32
        | Ty::I32
        | Ty::U64
        | Ty::I64
        | Ty::U128
        | Ty::I128
        | Ty::U256
        | Ty::I256
        | Ty::Timepoint
        | Ty::Duration
        | Ty::Address
        | Ty::MuxedAddress
        | Ty::Bytes
        | Ty::BytesN(_)
        | Ty::String
        | Ty::Symbol
        | Ty::Vec(_)
        | Ty::Map(..) => true,
        _ => false,
    }
}

impl Pool {
    // The same temporary area can serve every record. Never intern it
    // with the immutable strings and descriptors used by host calls.
    pub(super) fn values(&mut self, n: usize) -> usize {
        if self.scratch.len() < n * 8 {
            let start = self.data.len().next_multiple_of(8);
            self.scratch = start..start + n * 8;
            self.data.resize(self.scratch.end, 0);
        }
        self.scratch.start
    }
}

impl Body<'_> {
    pub(super) fn union_payload(
        &mut self,
        id: u32,
        tag: u32,
        len: u32,
        cases: &BTreeMap<String, Vec<Ty>>,
        view: Option<u32>,
    ) {
        // The host has already resolved the original sorted names. Merge
        // only complete, aligned blocks with exactly the same field types.
        // Ignoring their low index bits preserves all 32 tag bits and
        // every out-of-range index, even for arbitrary raw host responses.
        self.ops(&[S(tag), I::Block(Block::Empty)]);
        let layouts: Vec<_> = cases.values().collect();
        let mut first = 0;
        while first < layouts.len() {
            let fields = layouts[first];
            let mut width = 1;
            while first & width == 0
                && layouts
                    .get(first + width..first + 2 * width)
                    .is_some_and(|more| more.iter().all(|other| *other == fields))
            {
                width *= 2;
            }
            self.ops(&[G(tag)]);
            if width > 1 {
                self.ops(&[K(!(((width - 1) as i64) << 32)), I::I64And]);
            }
            self.ops(&[K(u32val(first)), I::I64Eq, I::If(Block::Empty), G(len)]);
            let last = u32val(fields.len() + 1);
            if fields.is_empty() {
                self.ops(&[K(last), I::I64GtU]);
            } else {
                // Combine rejection of extra fields with the first missing
                // item: lo <= len <= last iff len - lo <= last - lo, using
                // unsigned wrapping subtraction on the original Val words.
                let lo = u32val(1) + 1;
                self.ops(&[K(lo), I::I64Sub, K(last - lo), I::I64GtU]);
            }
            self.trap_if();
            for (i, ty) in fields.iter().enumerate() {
                // A host failure in the prefix precedes a later missing item.
                if i != 0 {
                    self.ops(&[G(len), K(u32val(i + 1)), I::I64LeU]);
                    self.trap_if();
                }
                self.vector_member(id, i + 1, ty, view);
            }
            self.ops(&[I::Br(1), I::End]);
            first += width;
        }
        self.ops(&[I::Unreachable, I::End]);
    }

    fn vector_member(&mut self, id: u32, index: usize, ty: &Ty, view: Option<u32>) {
        self.ops(&[G(id), K(u32val(index))]);
        self.host("vec_get");
        if let (Some(ptr), Ty::Named(_)) = (view, ty) {
            self.unpack_payload(ptr, ty);
            return;
        }
        self.check_member(ty);
        if self.probe {
            return;
        }
        // Enum payloads can contain decoded records, possibly
        // several layers down. A scalar wrapper can also change on decode.
        if self.capture.is_none() && needs_encoding(ty) {
            let value = self.temp();
            self.ops(&[S(value), G(id), K(u32val(index)), G(value)]);
            self.host("vec_put");
            self.ops(&[S(id)]);
        } else {
            self.ops(&[I::Drop]);
        }
    }

    fn sparse_unpack(&mut self, id: u32, keys: usize, dest: Destination, count: usize) {
        self.ops(&[G(id), K(u32val(keys))]);
        match dest {
            Destination::Scratch(pos) => self.ops(&[K(u32val(pos))]),
            Destination::Private(ptr) => self.ops(&[G(ptr), K(32), I::I64Shl, K(4), I::I64Or]),
        }
        self.ops(&[K(u32val(count))]);
        self.host("sparse_map_unpack_to_linear_memory");
    }

    pub(super) fn unpack_view(&mut self, id: u32, ptr: u32, ty: &Ty) {
        if let Ty::Tuple(fields) = ty {
            // The host checks the exact vector length before writing any
            // field. Unpack to the distinct slot of this physical read,
            // then validate even fields that no caller ever projects.
            self.ops(&[
                G(id),
                G(ptr),
                K(32),
                I::I64Shl,
                K(4),
                I::I64Or,
                K(u32val(fields.len())),
            ]);
            self.host("vec_unpack_to_linear_memory");
            assert!(self.check_in_place(Destination::Private(ptr), fields.iter(), false));
            self.ops(&[G(ptr)]);
            return;
        }
        if self.layout.page_views.contains(ty) {
            self.checked_map_view(id, ty);
            return;
        }
        let (fields, _) = self.defs.record_fields(ty).unwrap();
        let keys = self.names(fields.iter().map(|(key, _)| key));
        let dest = Destination::Private(ptr);
        self.sparse_unpack(id, keys, dest, fields.len());
        // The plan admits only required, word-preserving members. Keep
        // every check, even on fields unused by the eventual projection.
        assert!(self.check_in_place(dest, fields.iter().map(|(_, ty)| ty), false));
        self.ops(&[G(ptr)]);
    }

    pub(super) fn decode_record(&mut self, id: u32, fields: &Fields) {
        let keys = self.names(fields.iter().map(|(key, _)| key));
        let pos = self.imports.values(fields.len());
        let dest = Destination::Scratch(pos);
        self.sparse_unpack(id, keys, dest, fields.len());
        if self.check_in_place(dest, fields.iter().map(|(_, ty)| ty), false) {
            if !self.probe {
                self.record_from_buffer(keys, pos, fields.len(), false);
                self.ops(&[S(id)]);
            }
            return;
        }
        let locals = self.decode_fields(pos, fields.iter().map(|(_, ty)| ty));
        if !self.probe && self.capture.is_none() {
            self.write_record(keys, &locals, false);
            self.ops(&[S(id)]);
        }
    }

    pub(super) fn decode_tuple<'a>(
        &mut self,
        id: u32,
        fields: impl ExactSizeIterator<Item = &'a Ty> + Clone,
    ) {
        // Like the SDK's vec_unpack_to_slice, reject wrong arity in the
        // host before inspecting any field, including in fallible reads.
        let n = fields.len();
        let pos = self.imports.values(n);
        self.ops(&[G(id), K(u32val(pos)), K(u32val(n))]);
        self.host("vec_unpack_to_linear_memory");
        let rebuild = !self.probe && fields.clone().any(needs_encoding);
        if !self.check_in_place(Destination::Scratch(pos), fields.clone(), rebuild) {
            let locals = self.decode_fields(pos, fields);
            if rebuild {
                for slot in locals {
                    self.ops(&[G(slot)]);
                }
            }
        }
        if rebuild {
            self.invoke(Helper::Vector(n));
            self.ops(&[S(id)]);
        }
    }

    // A sparse unpack supplies Void for an absent key. Keep all validation
    // (and all host calls) in field order, including the short-circuiting
    // failure of a probe. Dense writes may reuse these exact input words.
    // A tuple that must be rebuilt consumes the checked fields in exactly
    // their load order. Keep them on the operand stack for the vector call.
    fn check_in_place<'a>(
        &mut self,
        dest: Destination,
        fields: impl Iterator<Item = &'a Ty> + Clone,
        keep: bool,
    ) -> bool {
        if self.capture.is_some() || !fields.clone().all(|t| preserves_buffer(self.defs, t)) {
            return false;
        }
        self.ops(&[I::Drop]);
        for (i, ty) in fields.enumerate() {
            let trivial = accepts_every_word(ty);
            if trivial && !keep {
                continue;
            }
            match dest {
                Destination::Scratch(pos) => self.ops(&[P((pos + 8 * i) as i32), I::I64Load(WORD)]),
                Destination::Private(ptr) => self.ops(&[
                    G(ptr),
                    I::I32WrapI64,
                    I::I64Load(w::MemArg {
                        offset: 8 * i as u64,
                        ..WORD
                    }),
                ]),
            }
            if !trivial {
                self.check_member(ty);
                if !self.probe && !keep {
                    self.ops(&[I::Drop]);
                }
            }
        }
        true
    }

    fn decode_fields<'a>(
        &mut self,
        pos: usize,
        fields: impl ExactSizeIterator<Item = &'a Ty>,
    ) -> Vec<u32> {
        self.ops(&[I::Drop]);
        // Copy all fields before checking the first. A nested conversion
        // is allowed to reuse the same linear memory.
        let locals: Vec<_> = (0..fields.len())
            .map(|i| {
                let slot = self.temp();
                self.ops(&[P((pos + 8 * i) as i32), I::I64Load(WORD), S(slot)]);
                slot
            })
            .collect();
        for (ty, &local) in fields.zip(&locals) {
            self.ops(&[G(local)]);
            self.check_member(ty);
            if !self.probe {
                self.ops(&[S(local)]);
            }
        }
        locals
    }

    pub(super) fn encode_record(&mut self, fields: &[String]) {
        // Expressions were evaluated in source order. Reorder only the
        // local indices, as the host expects ascending field names.
        let order = field_order(fields);
        let keys = self.names(order.iter().map(|&i| &fields[i as usize]));
        self.write_record(keys, &order, false);
    }

    // Both bulk host calls consume their input synchronously. All nested
    // conversions finish before this temporary buffer is populated.
    fn store_values(&mut self, locals: impl ExactSizeIterator<Item = u32>) -> usize {
        let pos = self.imports.values(locals.len());
        for (i, local) in locals.enumerate() {
            self.ops(&[P((pos + i * 8) as i32), G(local), I::I64Store(WORD)]);
        }
        pos
    }

    pub(super) fn new_vector(&mut self, count: usize) {
        let pos = self.store_values(0..count as u32);
        self.ops(&[K(u32val(pos)), K(u32val(count))]);
        self.host("vec_new_from_linear_memory");
    }

    pub(super) fn write_record(&mut self, keys: usize, locals: &[u32], sparse: bool) {
        let pos = self.store_values(locals.iter().copied());
        self.record_from_buffer(keys, pos, locals.len(), sparse);
    }

    fn record_from_buffer(&mut self, keys: usize, pos: usize, count: usize, sparse: bool) {
        self.ops(&[K(u32val(keys)), K(u32val(pos)), K(u32val(count))]);
        self.host(if sparse {
            "sparse_map_new_from_linear_memory"
        } else {
            "map_new_from_linear_memory"
        });
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/record_buffers.rs"]
mod tests;
