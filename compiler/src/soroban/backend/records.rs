//! Match SDK 30's sparse struct decoding and dense serialization. Only
//! decoded values change shape. A typed map or vector stays lazy.
use super::{adapters::u32val, *};
use I::{I32Const as P, I64Const as K, LocalGet as G, LocalSet as S};

const WORD: w::MemArg = w::MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

fn needs_encoding(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Named(_) | Ty::Tuple(_) | Ty::Option(_) | Ty::Result(..)
    )
}

impl Pool {
    // The same temporary area can serve every record. Never intern it
    // with the immutable strings and descriptors used by host calls.
    fn values(&mut self, n: usize) -> usize {
        if self.scratch.len() < n * 8 {
            let start = self.data.len().next_multiple_of(8);
            self.scratch = start..start + n * 8;
            self.data.resize(self.scratch.end, 0);
        }
        self.scratch.start
    }
}

impl Body<'_> {
    pub(super) fn vector_member(&mut self, id: u32, index: usize, ty: &Ty) {
        self.ops(&[G(id), K(u32val(index))]);
        self.host("vec_get");
        self.check_member(ty);
        if self.probe {
            return;
        }
        // Enum payloads can contain decoded records, possibly
        // several layers down. Scalar and lazy values keep their wire shape.
        if needs_encoding(ty) {
            let value = self.temp();
            self.ops(&[S(value), G(id), K(u32val(index)), G(value)]);
            self.host("vec_put");
            self.ops(&[S(id)]);
        } else {
            self.ops(&[I::Drop]);
        }
    }

    pub(super) fn decode_record(&mut self, id: u32, fields: &Fields) {
        let keys = self.names(fields.iter().map(|(key, _)| key));
        let pos = self.imports.values(fields.len());
        self.ops(&[
            G(id),
            K(u32val(keys)),
            K(u32val(pos)),
            K(u32val(fields.len())),
        ]);
        self.host("sparse_map_unpack_to_linear_memory");
        let locals = self.decode_fields(pos, fields.iter().map(|(_, ty)| ty));
        if !self.probe {
            self.write_record(keys, &locals);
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
        let changed = fields.clone().any(needs_encoding);
        let locals = self.decode_fields(pos, fields);
        if changed && !self.probe {
            for slot in locals {
                self.ops(&[G(slot)]);
            }
            self.invoke(Helper::Vector(n));
            self.ops(&[S(id)]);
        }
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
        let mut order: Vec<_> = (0..fields.len() as u32).collect();
        order.sort_unstable_by_key(|i| &fields[*i as usize]);
        let keys = self.names(order.iter().map(|&i| &fields[i as usize]));
        self.write_record(keys, &order);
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

    pub(super) fn write_record(&mut self, keys: usize, locals: &[u32]) {
        let pos = self.store_values(locals.iter().copied());
        self.ops(&[K(u32val(keys)), K(u32val(pos)), K(u32val(locals.len()))]);
        self.host("map_new_from_linear_memory");
    }
}
