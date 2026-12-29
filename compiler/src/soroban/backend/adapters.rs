//! Host Val validation, data construction and observable effects.
mod components;
mod extend;
use super::*;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

pub(super) enum Access {
    Ordinary,
    View(u32),
    Prepared,
}

pub(super) fn u32val(n: usize) -> i64 {
    ((n as i64) << 32) | 4
}

// These wire decoders leave every word unchanged. Option reserves Void
// and Result reserves Error, but either sentinel passes its own branch.
// This says nothing about the discriminant of a private Rust value.
pub(super) fn accepts_every_word(ty: &Ty) -> bool {
    match ty {
        Ty::Option(t) => accepts_every_word(t),
        Ty::Result(t, err) if **err == Ty::Error => accepts_every_word(t),
        _ => *ty == Ty::Val,
    }
}

impl Body<'_> {
    fn data(&mut self, bytes: &[u8], ty: &Ty) {
        if self.imports.shared_codec && *ty == Ty::String {
            self.string_literal(bytes);
            return;
        }
        if ty == &Ty::Symbol {
            // The SDK guest also takes the host path for invalid short
            // strings. Only a successful small encoding can bypass it.
            if let Ok(symbol) = soroban_env_common::Symbol::try_from_small_bytes(bytes) {
                self.ops(&[K(symbol.to_val().get_payload() as i64)]);
                return;
            }
            if self.imports.writes.symbols && self.symbol_literal(bytes) {
                return;
            }
        }
        self.data_range(bytes);
        self.host(match ty {
            Ty::Symbol => "symbol_new_from_linear_memory",
            Ty::String => "string_new_from_linear_memory",
            _ => "bytes_new_from_linear_memory",
        })
    }

    pub(super) fn intern_bytes(&mut self, bytes: &[u8]) -> usize {
        let pool = &mut *self.imports;
        *pool.offsets.entry(bytes.to_vec()).or_insert_with(|| {
            let pos = pool.data.len();
            pool.data.extend(bytes);
            pos
        })
    }

    fn data_range(&mut self, bytes: &[u8]) {
        let offset = self.intern_bytes(bytes);
        self.ops(&[K(u32val(offset)), K(u32val(bytes.len()))]);
    }

    // Materialize the complete source in disjoint memory before writing
    // the destination. The same host call as the literal path checks
    // offset + length, preserves the suffix and fills any gap with zeros.
    fn copy_slice(&mut self) {
        let (len, addr, after) = (self.temp(), self.temp(), self.temp());
        self.ops(&[G(2)]);
        self.host("bytes_len");
        self.ops(&[S(len)]);
        self.code.dynamic.push(self.code.ops.len());
        self.ops(&[
            K(0),
            I::LocalTee(addr),
            G(len),
            K(32),
            I::I64ShrU,
            I::I64Add,
            S(after),
        ]);
        self.reserve_scratch(after);
        self.ops(&[
            G(addr),
            K(32),
            I::I64Shl,
            K(u32val(0)),
            I::I64Or,
            S(addr),
            G(2),
            K(u32val(0)),
            G(addr),
            G(len),
        ]);
        self.host("bytes_copy_to_linear_memory");
        self.ops(&[I::Drop, G(0), G(1), G(addr), G(len)]);
        self.host("bytes_copy_from_linear_memory");
    }

    // Host bulk operations take a Wasm32 table of (address, length)
    // slices. Static data is shared across all adapters for the same type.
    pub(super) fn names<'a>(&mut self, names: impl ExactSizeIterator<Item = &'a String>) -> usize {
        let mut table = Vec::with_capacity(8 * names.len());
        for name in names {
            let offset = self.intern_bytes(name.as_bytes());
            table.extend((offset as u32).to_le_bytes());
            table.extend((name.len() as u32).to_le_bytes());
        }
        self.intern_bytes(&table)
    }

    fn symbol(&mut self, name: &str) {
        self.data(name.as_bytes(), &Ty::Symbol)
    }

    fn tag(&mut self, id: u32, tag: i64) {
        self.ops(&[G(id), I::I32WrapI64, I::I32Const(tag as i32), I::I32Ne]);
        self.trap_if();
    }

    pub(super) fn check_union(
        &mut self,
        id: u32,
        cases: &BTreeMap<String, Vec<Ty>>,
        view: Option<u32>,
    ) -> u32 {
        self.tag(id, 75);
        let len = self.temp();
        self.ops(&[G(id)]);
        self.host("vec_len");
        self.ops(&[S(len), G(len), K(u32val(0)), I::I64Eq]);
        self.trap_if();
        let tag = self.temp();
        self.ops(&[G(id), K(4)]);
        self.host("vec_get");
        self.ops(&[S(tag)]);
        self.check(tag, &Ty::Symbol);
        if let Some(ptr) = view {
            self.save_union_tag(ptr, tag);
        }
        // Use the same dispatch as the SDK. An unknown name raises
        // Value/MissingValue even in fallible conversion.
        let names = self.names(cases.keys());
        self.ops(&[G(tag), K(u32val(names)), K(u32val(cases.len()))]);
        self.host("symbol_index_in_linear_memory");
        self.union_payload(id, tag, len, cases, view);
        tag
    }

    fn check_tuple<'a>(&mut self, id: u32, types: impl ExactSizeIterator<Item = &'a Ty> + Clone) {
        self.tag(id, 75);
        self.decode_tuple(id, types);
    }

    pub(super) fn capture_authorization(&mut self, slot: u32, ty: &Ty) -> u32 {
        let args = self.temp();
        self.ops(&[K(2), S(args)]);
        self.capture = Some(args);
        self.check(slot, ty);
        self.capture = None;
        args
    }

    pub(super) fn authorization_args(&mut self, ty: &Ty) {
        let args = self.capture_authorization(0, ty);
        self.ops(&[G(args), K(2), I::I64Eq, I::If(Block::Result(I64))]);
        // A CreateContractHostFn has no constructor arguments. This
        // placeholder will never be included in that variant's output.
        self.data(&[], &Ty::Bytes);
        self.ops(&[I::Else, G(args)]);
        self.helper(&Call {
            op: Op::Render(Render::ValList),
            args: vec![Ty::Vec(Box::new(Ty::Val))],
            ret: Ty::OwnedText,
        });
        self.ops(&[I::End]);
    }

    pub(super) fn check(&mut self, id: u32, ty: &Ty) {
        let tag = ty.tag();
        match ty {
            t if accepts_every_word(t) => {}
            Ty::Curve(kind) => self.check_wrapper(id, *kind),
            Ty::Boxed(t) | Ty::Pinned(t) | Ty::AnyBox(t, _) => self.check(id, t),
            Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) => self.check(id, t),
            t if t.parse_tag() => self.check(id, &Ty::U32),
            Ty::Void | Ty::Bool => {
                self.ops(&[
                    G(id),
                    K(tag.unwrap() + i64::from(ty == &Ty::Bool)),
                    if ty == &Ty::Bool { I::I64GtU } else { I::I64Ne },
                ]);
                self.trap_if();
            }
            Ty::Error | Ty::InvokeError | Ty::ScError => {
                self.ops(&[G(id), K(255), I::I64And, K(tag.unwrap()), I::I64Ne]);
                self.trap_if();
            }
            Ty::Option(inner) => {
                self.ops(&[G(id), K(2), I::I64Ne, I::If(Block::Empty)]);
                self.check(id, inner);
                self.ops(&[I::End]);
            }
            Ty::Result(ok, err) => {
                // The branch itself checks exactly the SDK Error tag.
                // Declared errors still require the entire encoded word.
                let sdk_error = **err == Ty::Error;
                self.ops(&[
                    G(id),
                    K(255),
                    I::I64And,
                    K(3),
                    if sdk_error { I::I64Ne } else { I::I64Eq },
                    I::If(Block::Empty),
                ]);
                if sdk_error {
                    self.check(id, ok);
                } else {
                    self.check(id, err);
                    if !accepts_every_word(ok) {
                        self.ops(&[I::Else]);
                        self.check(id, ok);
                    }
                }
                self.ops(&[I::End]);
            }
            Ty::Array(t, n) if **t == Ty::U8 => self.check(id, &Ty::BytesN(*n)),
            Ty::BytesN(n) => {
                self.tag(id, tag.unwrap());
                self.ops(&[G(id)]);
                self.host("bytes_len");
                self.ops(&[K(u32val(*n as usize)), I::I64Ne]);
                self.trap_if();
            }
            Ty::Tuple(items) => self.check_tuple(id, items.iter()),
            Ty::LocalEnum(name) => self.tag(
                id,
                if self.defs.local_enums[name].scalar {
                    4
                } else {
                    75
                },
            ),
            // Private records are constructed internally. Projecting a
            // nested one checks its carrier without SDK sparse decoding.
            Ty::LocalRecord(_) | Ty::GenericRecord(_) => {
                // A tagged union, like a tuple struct, uses a vector.
                let named = self.defs.record_fields(ty).is_some_and(|(_, named)| named);
                self.tag(id, if named { 76 } else { 75 });
            }
            Ty::Named(name) => match &self.defs.types[name] {
                Data::TupleStruct(fields) => self.check_tuple(id, fields.iter().map(|(_, ty)| ty)),
                Data::Struct(fields) => {
                    self.tag(id, 76);
                    self.decode_record(id, fields);
                }

                Data::Enum(codes, error) => {
                    // The parser requires at least one declared code.
                    // Seed the conjunction with its first comparison.
                    for (index, &n) in codes.values().enumerate() {
                        self.ops(&[
                            G(id),
                            K(((n as i64) << 32) | if *error { 3 } else { 4 }),
                            I::I64Ne,
                        ]);
                        if index != 0 {
                            self.ops(&[I::I32And]);
                        }
                    }
                    self.trap_if();
                }
                Data::Union(cases) => {
                    self.check_union(id, cases, None);
                }
            },
            Ty::MuxedAddress => {
                self.ops(&[
                    G(id),
                    I::I32WrapI64,
                    I::I32Const(77),
                    I::I32Ne,
                    I::If(Block::Empty),
                ]);
                self.tag(id, tag.unwrap());
                self.ops(&[I::End]);
            }
            _ if (6..=14).contains(&tag.unwrap()) => {
                let small = tag.unwrap();
                self.ops(&[
                    G(id),
                    K(255),
                    I::I64And,
                    K(small),
                    I::I64Ne,
                    I::If(Block::Empty),
                ]);
                self.tag(id, if small == 14 { 74 } else { small + 58 });
                self.ops(&[I::End]);
            }
            _ => self.tag(id, tag.unwrap()),
        }
    }

    // The SDK's TryFromVal first validates the wire type. Scalar
    // conversion also reduces the value on *every* decode, including
    // tuple members and lazy vec_get. A byte field of the right length
    // with a noncanonical encoding panics even on the fallible path.
    fn check_wrapper(&mut self, id: u32, kind: Wrapper) {
        use Wrapper::*;
        let wire = kind.wire();
        self.check(id, &wire);
        if let Some(modulus) = kind.scalar_modulus() {
            if !self.probe {
                self.ops(&[G(id)]);
                self.literal(&Ty::U256, modulus);
                self.host("u256_rem_euclid");
                self.ops(&[S(id)]);
            }
            return;
        }
        let bound: &[u8] = match kind {
            Bn254Fp => &wrappers::BN_FP,
            Bls12381Fp | Bls12381Fp2 => &wrappers::BLS_FP,
            _ => return,
        };
        let count = if kind == Bls12381Fp2 { 2 } else { 1 };
        for part in 0..count {
            self.ops(&[G(id)]);
            if count > 1 {
                self.ops(&[
                    K(u32val(part * bound.len())),
                    K(u32val((part + 1) * bound.len())),
                ]);
                self.host("bytes_slice");
            }
            self.data(bound, &Ty::Bytes);
            self.host("obj_cmp");
            self.ops(&[K(0), I::I64GeS, I::If(Block::Empty), I::Unreachable, I::End]);
        }
    }

    pub(super) fn checked(&mut self, ty: &Ty) {
        let id = self.temp();
        self.ops(&[S(id)]);
        self.check(id, ty);
        self.ops(&[G(id)]);
    }

    fn vector<'a>(
        &mut self,
        head: impl IntoIterator<Item = &'a str>,
        args: impl IntoIterator<Item = u32>,
    ) {
        // Evaluate all arguments before touching shared scratch space.
        let mut count = 0;
        for s in head {
            self.symbol(s);
            count += 1;
        }
        for id in args {
            self.ops(&[G(id)]);
            count += 1;
        }
        if count == 0 {
            self.host("vec_new");
        } else {
            self.invoke(Helper::Vector(count));
        }
    }

    pub(super) fn storage(&mut self, name: &str, method: &str, ret: &Ty, access: Access) {
        let slot = &self.defs.storage[name];
        let key = self.temp();
        let offset = slot.keys.len() as u32;
        match &slot.layout {
            KeyLayout::Executable => {
                self.ops(&[G(0)]);
                self.host("create_executable_tag");
            }
            KeyLayout::Declared if offset == 1 => self.vector(Some(name), [0]),
            KeyLayout::Declared => self.symbol(name),
            KeyLayout::Symbol(id) => self.symbol(id),
            KeyLayout::Tagged(_) if matches!(access, Access::Prepared) => self.ops(&[G(0)]),
            KeyLayout::Tagged(id) => self.vector(Some(id.as_str()), 0..offset),
            KeyLayout::Direct | KeyLayout::Vector | KeyLayout::Map => self.ops(&[G(0)]),
        }
        self.ops(&[S(key)]);
        let domain = K(slot.domain);
        let input = [G(key), domain.clone()];
        if matches!(method, "get_or" | "get" | "lookup" | "has") {
            self.ops(&input);
            self.host("has_contract_data");
            if method == "has" {
                return;
            }
            if method == "get" {
                // SDK get().unwrap() checks presence first. A bare host
                // get would yield Storage/MissingValue instead of a Wasm trap.
                self.ops(&[I::I64Eqz]);
                self.trap_if();
            } else {
                self.ops(&[I::I32WrapI64, I::If(Block::Result(I64))]);
            }
        }
        self.ops(&[G(key)]);
        if method == "set" {
            self.ops(&[G(offset)]);
        }
        self.ops(&[domain]);
        match method {
            "get_or" | "get" | "lookup" => {
                self.host("get_contract_data");
                let ty = slot.read_type(method, ret);
                if let Access::View(ptr) = access {
                    let id = self.temp();
                    self.ops(&[S(id)]);
                    self.tag(id, if matches!(ty, Ty::Tuple(_)) { 75 } else { 76 });
                    self.unpack_view(id, ptr, ty);
                } else {
                    self.checked(ty);
                }
                if method == "lookup" {
                    self.lookup_result(ret);
                } else if method == "get_or" {
                    self.ops(&[I::Else, G(offset), I::End]);
                }
            }
            "set" => self.host("put_contract_data"),
            // SDK removal records a write even for an absent key. A
            // preflight "has" would silently change the ledger footprint.
            "remove" => self.host("del_contract_data"),
            _ => {
                self.ops(&[G(offset), G(offset + 1)]);
                if method == "extend_ttl" {
                    self.host("extend_contract_data_ttl")
                } else {
                    self.ops(&[G(offset + 2)]);
                    self.host("extend_contract_data_ttl_v2")
                }
            }
        }
    }

    fn event(&mut self, name: &str) {
        let def = &self.defs.events[name];
        self.vector(
            def.prefixes.iter().map(String::as_str),
            def.topics.iter().map(|n| *n as u32),
        );
        let data = (0..def.fields.len())
            .filter(|i| !def.topics.contains(i))
            .map(|i| i as u32)
            .collect::<Vec<_>>();
        use stellar_xdr::ScSpecEventDataFormat as Format;
        match def.format {
            Format::SingleValue if data.is_empty() => self.ops(&[K(2)]),
            Format::SingleValue => self.ops(&[G(data[0])]),
            Format::Vec => self.vector(None, data),
            Format::Map if data.is_empty() => self.host("map_new"),
            Format::Map => {
                let mut fields = data;
                fields.sort_unstable_by_key(|&i| &def.fields[i as usize].0);
                if !self.event_map(def, &fields) {
                    let keys = self.names(fields.iter().map(|&i| &def.fields[i as usize].0));
                    self.write_record(keys, &fields, def.sparse);
                }
            }
        }
        self.host("contract_event")
    }

    fn raw(&mut self, name: &str, c: &Call) {
        if name == "symbol_len" {
            self.ops(&[
                G(0),
                K(255),
                I::I64And,
                K(14),
                I::I64Eq,
                I::If(Block::Result(I64)),
                K(69),
                G(0),
                K(8),
                I::I64ShrU,
                I::I64Clz,
                I::I64Sub,
                K(6),
                I::I64DivU,
                K(32),
                I::I64Shl,
                K(4),
                I::I64Or,
                I::Else,
                G(0),
            ]);
            self.host(name);
            self.ops(&[I::End]);
            return;
        }
        if name == "get_id_from_muxed_address" && matches!(c.ret, Ty::Option(_)) {
            self.ops(&[
                G(0),
                K(255),
                I::I64And,
                K(78),
                I::I64Eq,
                I::If(Block::Result(I64)),
                G(0),
            ]);
            if self.imports.shared_codec || self.imports.writes.muxed {
                self.muxed_id();
            } else {
                self.host(name);
            }
            self.ops(&[I::Else, K(2), I::End]);
            return;
        }
        let (_, _, _, args, ret) = host::get(name).unwrap();
        if name == "get_address_from_muxed_address" {
            self.ops(&[
                G(0),
                K(255),
                I::I64And,
                K(77),
                I::I64Eq,
                I::If(Block::Result(I64)),
                G(0),
                I::Else,
            ]);
        }
        for (i, (ty, raw)) in c.args.iter().zip(*args).enumerate() {
            self.argument(i as u32, ty, raw)
        }
        if (self.imports.shared_codec || self.imports.writes.muxed)
            && name == "get_address_from_muxed_address"
        {
            self.muxed_address();
        } else {
            self.host(name);
        }
        match *ret {
            "i64" => self.host("obj_from_i64"),
            "u64" => self.host("obj_from_u64"),
            _ if *ret == "Val" || matches!(c.ret, Ty::BytesN(_) | Ty::Tuple(_)) => {
                self.checked(&c.ret)
            }
            _ => {}
        }
        if name == "get_address_from_muxed_address" {
            self.ops(&[I::End]);
        }
    }

    // Finish the branch opened by a bounds or membership check. The
    // successful arm already has its checked value on the stack. An
    // ambiguous payload needs the same private pair as a local Some.
    fn lookup_result(&mut self, ret: &Ty) {
        if matches!(ret, Ty::LocalOption(_)) {
            let value = self.temp();
            self.ops(&[
                S(value),
                K(1),
                I::Else,
                K(2),
                S(value),
                K(0),
                I::End,
                G(value),
            ]);
            self.invoke(Helper::Vector(2));
        } else {
            self.ops(&[I::Else, K(2), I::End]);
        }
    }

    fn lookup(&mut self, id: &str, inner: &Ty, ret: &Ty) {
        self.ops(&[G(0)]);
        if id == "map_get" {
            self.ops(&[G(1)]);
            self.host("map_has");
            self.ops(&[I::I32WrapI64]);
        } else {
            self.host(if id.starts_with("bytes_") {
                "bytes_len"
            } else {
                "vec_len"
            });
            if id.ends_with("_get") {
                self.ops(&[G(1), I::I64GtU]);
            } else {
                self.ops(&[K(4), I::I64Ne]);
            }
        }
        self.ops(&[I::If(Block::Result(I64)), G(0)]);
        if id.ends_with("_get") {
            self.ops(&[G(1)]);
        }
        self.host(id);
        self.checked(inner);
        self.lookup_result(ret);
    }

    pub(super) fn adapter(&mut self, c: &Call) {
        let n = c.args.len() as u32;
        match &c.op {
            Op::Literal(s) => self.literal(&c.ret, s),
            Op::Data(bytes) => self.data(bytes, &c.ret),
            Op::SymbolFromText { short } => self.symbol_from_text(*short),
            Op::SdkNeg(kind) => self.sdk_negative(*kind),
            Op::Unicode(table) => self.unicode(*table),
            Op::Tally(op) => self.tally(op, c, false),
            Op::Bits(op) => self.bits(op, &c.args[0], &c.ret),
            Op::Wire(op) => self.wire(op),
            Op::Render(how) => self.render(how),
            Op::IsVal(literal) => {
                self.ops(&[
                    G(0),
                    K(literal.map_or(2, i64::from)),
                    I::I64Eq,
                    I::I64ExtendI32U,
                ]);
            }
            Op::Accepts(ty) => {
                self.check(0, ty);
                self.ops(&[K(1)]);
            }
            Op::CopyBytes(bytes) => {
                self.ops(&[G(0), G(1)]);
                self.data_range(bytes);
                self.host("bytes_copy_from_linear_memory");
            }
            Op::CopySlice => self.copy_slice(),
            Op::ExtendSlice => self.extend_slice(),
            Op::FreshBytes => {
                self.ops(&[G(0), K(u32val(0))]);
                if let Ty::Array(_, n) = c.ret {
                    self.ops(&[K(u32val(n as usize))]);
                } else {
                    // A slice capacity only bounds its live length.
                    self.ops(&[G(0)]);
                    self.host("bytes_len");
                }
                self.host("bytes_slice");
            }
            Op::FreshVector => {
                // The local array already holds exactly these words in
                // order. A full slice allocates one new object without
                // re-reading each object-valued item into a guest handle.
                let (_, n) = c.ret.array().unwrap();
                self.ops(&[G(0), K(u32val(0)), K(u32val(n as usize))]);
                self.host("vec_slice");
            }
            // Err is a tagged value until it crosses a contract boundary.
            // A local caller may still handle it with match.
            Op::Failure => self.ops(&[G(0)]),
            Op::Check => {
                self.check(0, &c.ret);
                self.ops(&[G(0)])
            }
            Op::Representation => self.ops(&[G(0)]),
            Op::CheckedRangeSum => {
                // The preceding Check validated the u32 tag. For every
                // u32 n, n*n fits u64 and n*n - n is nonnegative and even.
                // Reject overflow before shifting the sum into the Val.
                self.ops(&[
                    G(0),
                    K(32),
                    I::I64ShrU,
                    I::LocalTee(0),
                    G(0),
                    I::I64Mul,
                    G(0),
                    I::I64Sub,
                    K(1),
                    I::I64ShrU,
                    I::LocalTee(0),
                    K(u32::MAX.into()),
                    I::I64GtU,
                ]);
                self.trap_if();
                self.ops(&[G(0), K(32), I::I64Shl, K(4), I::I64Or]);
            }
            Op::IntCast => self.int_cast(&c.args[0], &c.ret),
            Op::Convert if c.ret.integer().is_some() && c.args[0].integer().is_some() => {
                self.convert_number(&c.args[0], &c.ret)
            }
            Op::Convert => {
                self.check(0, &c.ret);
                self.ops(&[G(0)])
            }
            Op::Wrap if self.defs.forwards_val(&c.ret) => self.ops(&[G(0)]),
            Op::Wrap => {
                if matches!(c.ret, Ty::Result(..)) {
                    self.ops(&[G(0), K(255), I::I64And, K(3), I::I64Eq]);
                } else {
                    self.ops(&[G(0), K(2), I::I64Eq]);
                }
                self.trap_if();
                self.ops(&[G(0)]);
            }
            Op::Arithmetic(op) => {
                if (self.imports.shared_codec || self.imports.wide_reads)
                    && c.args == [Ty::I128, Ty::I128]
                    && matches!(op.as_str(), "+" | "-")
                {
                    self.immediate_sum(op == "-");
                }
                self.arithmetic(op, &c.args[0]);
            }
            Op::CarryProduct(part) => self.carry_product(&c.args[0], *part),
            Op::CarrySum { subtract, part } => self.carry_sum(&c.args[0], *subtract, *part),
            Op::Optional(Optional::Narrow(t)) => self.convert_number(&c.args[0], t),
            Op::Optional(Optional::Arithmetic(op)) => self.arithmetic(op, &c.args[0]),
            Op::Optional(Optional::Lookup(id, t)) => self.lookup(id, t, &c.ret),
            Op::Host(id) | Op::ExplicitHost(id) => self.raw(id, c),
            Op::Storage(key, id) => self.storage(key, id, &c.ret, Access::Ordinary),
            Op::Event(id) => self.event(id),
            Op::Publish => self.raw("contract_event", c),
            Op::Assert => {
                self.ops(&[
                    G(0),
                    I::I64Eqz,
                    I::If(Block::Empty),
                    I::Unreachable,
                    I::End,
                    K(2),
                ]);
            }
            Op::Guard(error, _) => {
                self.ops(&[
                    G(0),
                    I::I64Eqz,
                    I::If(Block::Empty),
                    match error {
                        Some(code) => K(((*code as i64) << 32) | 3),
                        None => G(1),
                    },
                ]);
                self.host("fail_with_error");
                self.ops(&[I::Unreachable, I::End, K(2)]);
            }
            Op::External(invocation) => {
                self.ops(&[G(0)]);
                if let Some(id) = &invocation.method {
                    self.symbol(id);
                    self.vector(None, 1..n);
                } else {
                    self.ops(&[G(1), G(2)])
                }
                self.host(if invocation.fallible {
                    "try_call"
                } else {
                    "call"
                });
                self.checked(&c.ret)
            }
            Op::Pack(_) if c.ret == Ty::Bytes => {
                let start = self.imports.values((n as usize).div_ceil(8));
                for i in 0..n {
                    self.ops(&[
                        I::I32Const(start as i32),
                        G(i),
                        K(32),
                        I::I64ShrU,
                        I::I64Store8(w::MemArg {
                            offset: i.into(),
                            align: 0,
                            memory_index: 0,
                        }),
                    ]);
                }
                self.ops(&[K(u32val(start)), K(u32val(n as usize))]);
                self.host("bytes_new_from_linear_memory");
            }
            Op::Pack(fields)
                if self
                    .defs
                    .record_fields(&c.ret)
                    .is_some_and(|(_, named)| named) =>
            {
                self.encode_record(fields);
            }
            Op::Pack(_) => self.vector(None, 0..n),
            Op::Variant(id) => self.vector(Some(id.as_str()), 0..n),
            Op::Field(key) => {
                self.ops(&[G(0)]);
                if let Ok(index) = key.parse() {
                    self.ops(&[K(u32val(index))]);
                    self.host("vec_get");
                } else {
                    self.symbol(key);
                    self.host("map_get");
                }
                // An array selected from a local pair has already been
                // constructed or checked on the path into that pair.
                // Keep the Bytes tag guard. A lazy SDK lookup enters
                // through Op::Host and must check the exact length.
                if matches!(
                    c.args[0],
                    Ty::Tuple(_) | Ty::LocalResult(..) | Ty::LocalOption(_)
                ) {
                    match &c.ret {
                        t if t.fixed_bytes().is_some() => return self.checked(&Ty::Bytes),
                        Ty::Result(ok, err) if ok.fixed_bytes().is_some() => {
                            return self.checked(&Ty::Result(Box::new(Ty::Bytes), err.clone()));
                        }
                        _ => {}
                    }
                }
                self.checked(&c.ret)
            }
            // An Error carries its category in the low word (the contract
            // category is zero) and its code in the high word of a Val.
            Op::MakeError(kind) => self.ops(&[
                G(0),
                K(!0xffff_ffff),
                I::I64And,
                K((i64::from(*kind) << 8) | 3),
                I::I64Or,
            ]),
            Op::ErrorIs(kind) => self.ops(&[
                G(0),
                I::I32WrapI64,
                I::I32Const((*kind as i32) << 8 | 3),
                I::I32Eq,
                I::I64ExtendI32U,
            ]),
            Op::IsContractError => self.ops(&[
                G(0),
                I::I32WrapI64,
                I::I32Const(3),
                I::I32Eq,
                I::I64ExtendI32U,
            ]),
            Op::ErrorCode => self.ops(&[G(0), K(!0xffff_ffff), I::I64And, K(4), I::I64Or]),
            Op::UnwrapError => {
                self.ops(&[G(0), K(255), I::I64And, K(3), I::I64Ne]);
                self.trap_if();
                self.ops(&[G(0)])
            }
            Op::IsSome | Op::Unwrap | Op::Or => {
                if c.op == Op::Or {
                    self.ops(&[G(1), G(0)]);
                }
                let test = if c.op == Op::IsSome {
                    I::I64Ne
                } else {
                    I::I64Eq
                };
                if matches!(c.args[0], Ty::Result(..)) {
                    self.ops(&[G(0), K(255), I::I64And, K(3), test]);
                } else {
                    self.ops(&[G(0), K(2), test]);
                }
                if c.op == Op::IsSome {
                    self.ops(&[I::I64ExtendI32U]);
                } else if c.op == Op::Unwrap {
                    self.trap_if();
                    self.ops(&[G(0)]);
                } else {
                    self.ops(&[I::Select])
                }
            }
        }
    }
}
