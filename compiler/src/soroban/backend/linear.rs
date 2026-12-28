//! A bounded method can keep private Rust sequence snapshots in Wasm
//! memory. Each allocating call site receives its own disjoint interval.
//! Slices are immutable views into an existing interval. A write copies
//! into a fresh interval, so aliases and sibling borrows retain their
//! usual value semantics. Only checked private array leaves may receive a
//! descriptor from a caller. No descriptor may cross the host boundary.
use super::*;
use std::collections::VecDeque;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

mod cycles;
mod fixed;
pub(super) mod indexed;
mod keys;
mod output;
mod pairs;
mod plan;
mod records;
mod sources;
pub(in crate::soroban) use sources::forward_rows;
mod tuples;
pub(super) mod writebacks;

const WORD: w::MemArg = w::MemArg {
    offset: 0,
    align: 3,
    memory_index: 0,
};

#[derive(Default)]
pub(super) struct Space {
    enabled: bool,
    // The entire direct-call component shares guest-relative handles.
    pub(super) observes_handles: bool,
    // In a closed fixed-array plan, only the array adapters use memory.
    // Every other helper, including storage, auth and events, stays typed.
    fixed: bool,
    // A general plan can also prove exact extents for individual
    // local arrays with one dominating constructor.
    snapshots: BTreeMap<u32, Ty>,
    writebacks: BTreeMap<u32, Box<writebacks::Writeback>>,
    // Only a final, unique byte or vector conversion can materialize
    // an SDK result. All earlier conversions remain private views.
    output: Option<Call>,
    // One method-local conditional pair, consumed by adjacent projections.
    // This is never a change to the general tuple or public ABI.
    pair: Option<Ty>,
    // Exact typed calls whose records are private to a checked use chain.
    // No constructor, storage operation or field in another method opts in
    // simply because it has the same nominal type.
    records: BTreeSet<Call>,
    // A closed enum can pass its already encoded key straight through
    // a projection to several matching ledger accesses.
    prepared: BTreeSet<Call>,
    // Private scalar arrays arrive as host vectors. Only the selected
    // leaf method sees a descriptor after copying each argument once.
    pub(super) inputs: Vec<u32>,
    bytes: usize,
    // (relative start, capacity in words), in method encoding order.
    offsets: VecDeque<(usize, usize)>,
    start: usize,
}

impl Space {
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }
    pub(super) fn relocate(&mut self, start: usize) {
        self.start = start;
    }
    pub(super) fn buffered(&self, c: &Call) -> bool {
        if self.records.contains(c) {
            return true;
        }
        if matches!(c.op, Op::FreshVector | Op::FreshBytes) {
            // A plain immutable view suffices when only content escapes.
            return !self.observes_handles;
        }
        if self.fixed {
            fixed::buffered(c) || self.output.as_ref() == Some(c)
        } else {
            self.enabled
                && (local(c)
                    || self.output.as_ref() == Some(c)
                    || self.pair.as_ref().is_some_and(|t| match &c.op {
                        Op::Pack(_) => &c.ret == t,
                        Op::Field(_) => c.args.first() == Some(t),
                        _ => false,
                    }))
        }
    }
    pub(super) fn helper(&self, c: &Call) -> Helper {
        if self.prepared.contains(c) {
            return if matches!(c.op, Op::Variant(_)) {
                Helper::Typed(c.clone())
            } else {
                Helper::Keyed(c.clone())
            };
        }
        if self.buffered(c) {
            Helper::Buffer(c.clone())
        } else {
            Helper::Typed(c.clone())
        }
    }
    pub(super) fn address(&mut self) -> i64 {
        let (offset, n) = self.offsets.pop_front().unwrap();
        ((n as i64) << 32) | ((self.start + offset) as i64)
    }
}

fn private(t: &Ty) -> bool {
    match t {
        Ty::HeapVec(_)
        | Ty::HeapDeque(_)
        | Ty::HeapList(_)
        | Ty::BinaryHeap(_)
        | Ty::OwnedText
        | Ty::Vec(_)
        | Ty::Bytes
        | Ty::BytesN(_)
        | Ty::Array(..)
        | Ty::Slice(..)
        | Ty::Text(_)
        | Ty::Utf8Chunk(_)
        | Ty::Utf8Error => true,
        Ty::Tuple(fields) => fields
            .iter()
            .any(|field| private(field) || matches!(field, Ty::Char | Ty::Surrogate)),
        Ty::Option(t) | Ty::LocalOption(t) => private(t),
        Ty::LocalResult(a, b) => {
            // Slice search indices and mapped disjoint selections are
            // local (success, payload) pairs. A successful zero and an
            // error with payload zero must remain distinguishable.
            private(a)
                || private(b)
                || b.parse_tag()
                || matches!(**b, Ty::ConversionError(_))
                || matches!((&**a, &**b), (Ty::U32, Ty::U32 | Ty::DisjointError))
        }
        _ => false,
    }
}
fn local(c: &Call) -> bool {
    match &c.op {
        Op::Tally(_) | Op::Host(_) | Op::Data(_) | Op::Bits(BitOp::EncodeLe | BitOp::DecodeLe) => {
            true
        }
        Op::Pack(_) => private(&c.ret),
        Op::Field(_) => private(&c.args[0]),
        _ => false,
    }
}

pub(super) fn allocates(c: &Call) -> bool {
    match &c.op {
        Op::Storage(..) => true,
        Op::Pack(_) => !output::tuple(c),
        Op::Data(_) | Op::Bits(BitOp::EncodeLe) => true,
        Op::Host(name) => matches!(
            name.as_str(),
            "vec_append"
                | "bytes_append"
                | "vec_insert"
                | "bytes_insert"
                | "vec_del"
                | "bytes_del"
                | "vec_put"
                | "bytes_put"
                | "bytes_push"
                | "vec_push_back"
        ),
        _ => false,
    }
}

impl Body<'_> {
    // The low half of an internal descriptor is an aligned byte address.
    // The high half counts words. An empty interval can never equal Void.
    // Elements of a fixed, local integer array have canonical words.
    // Read each position once. The sum cannot exceed the array length.
    pub(super) fn tally(&mut self, op: &str, c: &Call, private: bool) {
        let (elem, n) = c.args[0].array().unwrap();
        let t = match elem {
            Ty::NonZero(t) => t.as_ref(),
            t => t,
        };
        let base = if private {
            None
        } else {
            let at = self.imports.values(n as usize);
            self.ops(&[
                G(0),
                K(adapters::u32val(at)),
                K(adapters::u32val(n as usize)),
            ]);
            self.host("vec_unpack_to_linear_memory");
            self.ops(&[I::Drop]);
            Some(at)
        };
        self.ops(&[K(0)]);
        for i in 0..n {
            if let Some(addr) = base {
                self.ops(&[I::I32Const(addr as i32)]);
            } else {
                self.start(0);
            }
            self.ops(&[
                I::I64Load(w::MemArg {
                    offset: u64::from(i) * 8,
                    ..WORD
                }),
                G(1),
                Self::word_comparison(op, t),
                I::I64ExtendI32U,
                I::I64Add,
            ]);
        }
        self.ops(&[K(32), I::I64Shl, K(4), I::I64Or]);
    }

    pub(super) fn copy_input(&mut self) {
        // Descriptor format is (width in words << 32) | byte address.
        // The host expects the low 32 bits and high 32 bits separately,
        // each as a tagged U32. It checks the complete vector length.
        self.ops(&[
            G(0),
            G(1),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            G(1),
            K(!0xffff_ffff),
            I::I64And,
            K(4),
            I::I64Or,
        ]);
        self.host("vec_unpack_to_linear_memory");
        self.ops(&[I::Drop, G(1)]);
    }

    fn length(&mut self, id: u32) {
        self.ops(&[G(id), K(32), I::I64ShrU]);
    }
    fn start(&mut self, id: u32) {
        self.ops(&[G(id), I::I32WrapI64]);
    }
    fn descriptor(&mut self, ptr: u32, n: u32) {
        self.start(ptr);
        self.ops(&[I::I64ExtendI32U, G(n), K(32), I::I64Shl, I::I64Or]);
    }
    fn position(&mut self, base: u32, index: u32) {
        // Use the high 32 bits even for append, where the index itself
        // is a descriptor. The final wrap discards the length of base
        // and every carry above the Wasm32 byte address.
        self.ops(&[G(base)]);
        self.length(index);
        self.ops(&[K(3), I::I64Shl, I::I64Add, I::I32WrapI64]);
    }
    fn check_index(&mut self) {
        // At equal high halves, a read or write at len must fail for
        // every possible low address. Saturate just the low half.
        self.ops(&[G(1), K(0xffff_ffff), I::I64Or, G(0), I::I64GeU]);
        self.trap_if();
    }
    fn copy_words(&mut self, from: u32) {
        self.start(from);
        self.length(from);
        self.copy_run();
    }
    // dst, src (Wasm addresses), count (untagged number of words).
    fn copy_run(&mut self) {
        self.ops(&[
            K(3),
            I::I64Shl,
            I::I32WrapI64,
            I::MemoryCopy {
                src_mem: 0,
                dst_mem: 0,
            },
        ]);
    }
    fn checked_size(&mut self, ptr: u32) -> u32 {
        let n = self.temp();
        self.ops(&[I::LocalTee(n)]);
        self.length(ptr);
        self.ops(&[I::I64GtU]);
        self.trap_if();
        n
    }
    fn store_item(&mut self, v: u32, op: &str) {
        if op.starts_with("bytes") {
            self.length(v);
            self.ops(&[K(255), I::I64GtU]);
            self.trap_if();
        }
        self.ops(&[G(v), I::I64Store(WORD)]);
    }
    // Copy two disjoint runs into a fresh snapshot. Insertion at len
    // has an empty suffix. Deletion at len fails before the subtraction.
    // The address of the changed word can be one past a run, including
    // when deleting the only item from a nonempty buffer.
    fn buffer_splice(&mut self, ptr: u32, op: &str) {
        let insert = op.ends_with("_insert");
        if insert {
            self.length(1);
            self.length(0);
            self.ops(&[I::I64GtU]);
            self.trap_if();
        } else {
            self.check_index();
        }
        self.length(0);
        self.ops(&[K(if insert { 1 } else { -1 }), I::I64Add]);
        let n = self.checked_size(ptr);

        self.start(ptr);
        self.start(0);
        self.length(1);
        self.copy_run();

        self.position(ptr, 1);
        if insert {
            self.ops(&[I::I32Const(8), I::I32Add]);
        }
        self.position(0, 1);
        if !insert {
            self.ops(&[I::I32Const(8), I::I32Add]);
        }
        // Either input_len - index or output_len - index is the
        // number of trailing words preserved by this edit.
        if insert {
            self.length(0);
        } else {
            self.ops(&[G(n)]);
        }
        self.length(1);
        self.ops(&[I::I64Sub]);
        self.copy_run();

        if insert {
            self.position(ptr, 1);
            self.store_item(2, op);
        }
        self.descriptor(ptr, n);
    }
    fn buffer_write(&mut self, ptr: u32, op: &str) {
        let replace = op.ends_with("_put");
        let append = op.ends_with("_append");
        if replace {
            self.check_index();
        }
        self.length(0);
        if append {
            self.length(1);
            self.ops(&[I::I64Add]);
        } else if !replace {
            self.ops(&[K(1), I::I64Add]);
        }
        let n = self.checked_size(ptr);
        self.start(ptr);
        if replace {
            // A replacement changes neither the length nor the copy
            // count. Reuse the value that just passed the capacity guard.
            self.start(0);
            self.ops(&[G(n)]);
            self.copy_run();
        } else {
            self.copy_words(0);
        }
        self.position(ptr, if replace { 1 } else { 0 });
        if append {
            self.copy_words(1);
        } else {
            self.store_item(if replace { 2 } else { 1 }, op);
        }
        self.descriptor(ptr, n);
    }
    // The compressed result is the last use of this method's private
    // memory. Read each U32Val's low payload byte (little-endian offset
    // four) and write it behind all future reads, including for a slice
    // of an earlier buffer. Only the new SDK object crosses the ABI.
    fn output_bytes(&mut self) {
        let i = self.temp();
        let byte = w::MemArg { align: 0, ..WORD };
        self.ops(&[
            I::Block(Block::Empty),
            I::Loop(Block::Empty),
            G(i),
            G(0),
            K(!0xffff_ffff),
            I::I64And,
            I::I64GeU,
            I::BrIf(1),
        ]);
        self.start(0);
        self.length(i);
        self.ops(&[I::I32WrapI64, I::I32Add]);
        self.position(0, i);
        self.ops(&[
            I::I32Load8U(w::MemArg { offset: 4, ..byte }),
            I::I32Store8(byte),
            G(i),
            K(1 << 32),
            I::I64Add,
            S(i),
            I::Br(0),
            I::End,
            I::End,
            G(0),
            K(32),
            I::I64Shl,
            K(4),
            I::I64Or,
            G(i),
            K(4),
            I::I64Or,
        ]);
        self.host("bytes_new_from_linear_memory");
    }

    // Private bytes occupy tagged u32 slots, even for signed inputs.
    // Keep addresses in increasing order and reverse only significance.
    pub(super) fn byte_codec(&mut self, c: &Call, big: bool) {
        let write = c.op == Op::Bits(BitOp::EncodeLe);
        let ty = if write { &c.args[0] } else { &c.ret };
        let (bits, signed) = ty.integer().unwrap();
        let size = bits / 8;
        if !write {
            self.ops(&[K(ty.tag().unwrap())]);
        }
        for i in 0..size {
            let offset = u64::from(8 * i);
            let shift = i64::from(8 * if big { size - 1 - i } else { i });
            if write {
                self.start(1);
                self.ops(&[G(0)]);
                if shift != 0 {
                    self.ops(&[K(shift), I::I64ShrU]);
                }
                self.ops(&[
                    K(255 << 32),
                    I::I64And,
                    K(4),
                    I::I64Or,
                    I::I64Store(w::MemArg { offset, ..WORD }),
                ]);
            } else {
                self.start(0);
                if i + 1 == size {
                    // Retain the full final load. This gives exactly the
                    // same memory bound, even at an unaligned address.
                    self.ops(&[
                        I::I64Load(w::MemArg { offset, ..WORD }),
                        K(255 << 32),
                        I::I64And,
                    ]);
                    if shift != 0 {
                        self.ops(&[K(shift), I::I64Shl]);
                    }
                } else {
                    // In little-endian memory, bits 32..39 are byte 4.
                    // Neither the low tag nor high payload bits contribute.
                    self.ops(&[
                        I::I64Load8U(w::MemArg {
                            offset: offset + 4,
                            align: 0,
                            ..WORD
                        }),
                        K(32 + shift),
                        I::I64Shl,
                    ]);
                }
                self.ops(&[I::I64Or]);
            }
        }
        if write {
            self.ops(&[G(1)]);
        } else if signed && bits < 32 {
            let shift = K(i64::from(32 - bits));
            self.ops(&[shift.clone(), I::I64Shl, shift, I::I64ShrS]);
        }
    }

    pub(super) fn buffer(&mut self, c: &Call) -> Res<()> {
        let ptr = c.args.len() as u32;
        match &c.op {
            Op::Storage(key, method) => {
                self.storage(key, method, &c.ret, adapters::Access::View(ptr))
            }
            // A private single-payload variant is represented by the
            // payload itself. The storage adapter still encodes its tag.
            Op::Variant(_) => self.ops(&[G(0)]),
            // An unobserved copy keeps the immutable host object or the
            // private descriptor materialized by the terminal view.
            Op::FreshVector | Op::FreshBytes => self.ops(&[G(0)]),
            Op::Representation if matches!(c.ret, Ty::Vec(_)) => self.output_vector(ptr),
            Op::Pack(_) if output::tuple(c) => self.output_vector(ptr),
            Op::Representation if c.ret == Ty::Bytes => self.output_bytes(),
            Op::Convert if c.ret == Ty::Bytes => {
                let [Ty::BytesN(n)] = c.args.as_slice() else {
                    return Err("expected a fixed byte output view".into());
                };
                // The plan supplies a bound. Verify the actual descriptor
                // length before compacting, then retain Convert's complete
                // BytesObject tag check on the single host reply.
                self.length(0);
                self.ops(&[K(i64::from(*n)), I::I64Ne]);
                self.trap_if();
                self.output_bytes();
                self.ops(&[I::LocalTee(0)]);
                self.check(0, &c.ret);
            }
            Op::Bits(BitOp::EncodeLe | BitOp::DecodeLe) => self.byte_codec(c, false),
            Op::Pack(_) | Op::Data(_) => {
                let values = match &c.op {
                    Op::Pack(keys) if matches!(c.ret, Ty::Named(_)) => {
                        // Evaluate every operand in source order. Only
                        // the stores use the sorted wire-field order.
                        super::records::field_order(keys)
                            .into_iter()
                            .map(G)
                            .collect()
                    }
                    Op::Data(bytes) => bytes
                        .iter()
                        .map(|v| K(adapters::u32val(*v as usize)))
                        .collect(),
                    _ => (0..ptr).map(G).collect::<Vec<_>>(),
                };
                for (i, value) in values.into_iter().enumerate() {
                    self.start(ptr);
                    self.ops(&[
                        value,
                        I::I64Store(w::MemArg {
                            offset: (8 * i) as u64,
                            ..WORD
                        }),
                    ]);
                }
                self.ops(&[G(ptr)]);
            }
            Op::Tally(op) => self.tally(op, c, true),
            Op::Field(key) => {
                if self.layout.page_views.contains(&c.args[0]) {
                    self.map_view_field(key);
                    return Ok(());
                }
                let index = match &c.args[0] {
                    Ty::Named(name) => match &self.defs.types[name] {
                        Data::Struct(fields) => {
                            fields.iter().position(|(k, _)| k == key).unwrap() as u64
                        }
                        _ => {
                            // Inverse of the private variant above.
                            self.ops(&[G(0)]);
                            return Ok(());
                        }
                    },
                    _ => key.parse::<u64>().unwrap(),
                };
                self.start(0);
                let offset = 8 * index;
                self.ops(&[I::I64Load(w::MemArg { offset, ..WORD })]);
            }
            Op::Host(id) => match id.as_str() {
                "vec_new" | "bytes_new" => self.ops(&[K(0)]),
                "vec_len" | "bytes_len" => {
                    self.ops(&[G(0), K(!0xffff_ffff), I::I64And, K(4), I::I64Or]);
                }
                "vec_get" | "bytes_get" => {
                    self.check_index();
                    self.position(0, 1);
                    self.ops(&[I::I64Load(WORD)]);
                }
                "vec_slice" | "bytes_slice" => {
                    // A slice ending at len is legal. Zero the low half
                    // of end so equality cannot trip the strict bound.
                    self.ops(&[
                        G(2),
                        K(!0xffff_ffff),
                        I::I64And,
                        G(0),
                        I::I64GtU,
                        G(1),
                        G(2),
                        I::I64GtU,
                        I::I32Or,
                    ]);
                    self.trap_if();
                    self.position(0, 1);
                    self.ops(&[I::I64ExtendI32U, G(2), G(1), I::I64Sub, I::I64Or]);
                }
                name @ ("bytes_del" | "vec_del" | "bytes_insert" | "vec_insert") => {
                    self.buffer_splice(ptr, name)
                }
                other if allocates(c) => self.buffer_write(ptr, other),
                _ => return Err("unexpected host operation on a private buffer".into()),
            },
            _ => return Err("unexpected private buffer adapter".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/linear.rs"]
mod tests;
