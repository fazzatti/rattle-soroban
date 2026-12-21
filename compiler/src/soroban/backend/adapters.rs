//! Host Val validation, data construction and observable effects.
use super::*;
use I::{I64Const as K, LocalGet as G, LocalSet as S};

pub(super) fn u32val(n: usize) -> i64 {
    ((n as i64) << 32) | 4
}

impl Body<'_> {
    fn data(&mut self, bytes: &[u8], ty: &Ty) {
        if ty == &Ty::Symbol && bytes.len() <= 9 {
            self.ops(&[K(crate::wasm::symbol(std::str::from_utf8(bytes).unwrap()))]);
            return;
        }
        self.data_range(bytes);
        self.host(match ty {
            Ty::Symbol => "symbol_new_from_linear_memory",
            Ty::String => "string_new_from_linear_memory",
            _ => "bytes_new_from_linear_memory",
        })
    }

    fn intern_bytes(&mut self, bytes: &[u8]) -> usize {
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

    fn check_tuple<'a>(&mut self, id: u32, types: impl ExactSizeIterator<Item = &'a Ty> + Clone) {
        self.tag(id, 75);
        self.decode_tuple(id, types);
    }

    fn check(&mut self, id: u32, ty: &Ty) {
        let tag = ty.tag();
        match ty {
            Ty::Val => {}
            Ty::Curve(kind) => self.check(id, &kind.wire()),
            Ty::Void | Ty::Bool => {
                self.ops(&[
                    G(id),
                    K(tag.unwrap() + i64::from(ty == &Ty::Bool)),
                    if ty == &Ty::Bool { I::I64GtU } else { I::I64Ne },
                ]);
                self.trap_if();
            }
            Ty::Error | Ty::InvokeError => {
                self.ops(&[G(id), K(255), I::I64And, K(tag.unwrap()), I::I64Ne]);
                self.trap_if();
            }
            Ty::Option(inner) => {
                self.ops(&[G(id), K(2), I::I64Ne, I::If(Block::Empty)]);
                self.check(id, inner);
                self.ops(&[I::End]);
            }
            Ty::Result(ok, err) => {
                self.ops(&[
                    G(id),
                    K(255),
                    I::I64And,
                    K(3),
                    I::I64Eq,
                    I::If(Block::Empty),
                ]);
                self.check(id, err);
                self.ops(&[I::Else]);
                self.check(id, ok);
                self.ops(&[I::End]);
            }
            Ty::BytesN(n) => {
                self.tag(id, tag.unwrap());
                self.ops(&[G(id)]);
                self.host("bytes_len");
                self.ops(&[K(u32val(*n as usize)), I::I64Ne]);
                self.trap_if();
            }
            Ty::Tuple(items) => self.check_tuple(id, items.iter()),
            Ty::Named(name) => match &self.defs.types[name] {
                Data::TupleStruct(fields) => self.check_tuple(id, fields.iter().map(|(_, ty)| ty)),
                Data::Struct(fields) => {
                    self.tag(id, 76);
                    self.decode_record(id, fields);
                }

                Data::Enum(codes, error) => {
                    self.ops(&[I::I32Const(1)]);
                    for &n in codes.values() {
                        self.ops(&[
                            G(id),
                            K(((n as i64) << 32) | if *error { 3 } else { 4 }),
                            I::I64Ne,
                            I::I32And,
                        ]);
                    }
                    self.trap_if();
                }
                Data::Union(cases) => {
                    self.tag(id, 75);
                    self.ops(&[G(id)]);
                    self.host("vec_len");
                    self.ops(&[K(4), I::I64Eq]);
                    self.trap_if();
                    let tag = self.temp();
                    self.ops(&[G(id), K(4)]);
                    self.host("vec_get");
                    self.ops(&[S(tag)]);
                    self.check(tag, &Ty::Symbol);
                    // Use the same dispatch as the SDK. An unknown name
                    // raises Value/MissingValue even in fallible conversion.
                    let names = self.names(cases.keys());
                    self.ops(&[G(tag), K(u32val(names)), K(u32val(cases.len()))]);
                    self.host("symbol_index_in_linear_memory");
                    self.ops(&[S(tag), I::Block(Block::Empty)]);
                    for (index, fields) in cases.values().enumerate() {
                        self.ops(&[
                            G(tag),
                            K(u32val(index)),
                            I::I64Eq,
                            I::If(Block::Empty),
                            G(id),
                        ]);

                        self.host("vec_len");
                        self.ops(&[K(u32val(fields.len() + 1)), I::I64Ne]);
                        self.trap_if();
                        for (i, ty) in fields.iter().enumerate() {
                            self.vector_member(id, i + 1, ty);
                        }
                        self.ops(&[I::Br(1), I::End]);
                    }
                    self.ops(&[I::Unreachable, I::End]);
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

    fn checked(&mut self, ty: &Ty) {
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

    fn storage(&mut self, name: &str, method: &str, ret: &Ty) {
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
            KeyLayout::Tagged(id) => self.vector(Some(id.as_str()), 0..offset),
            KeyLayout::Direct => self.ops(&[G(0)]),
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
                if method == "lookup" {
                    // A present void Val cannot be represented as Some(void).
                    self.checked(&slot.value);
                    let value = self.temp();
                    self.ops(&[S(value), G(value), K(2), I::I64Eq]);
                    self.trap_if();
                    self.ops(&[G(value), I::Else, K(2), I::End]);
                    return;
                }
                self.checked(ret);
                if method == "get_or" {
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
            Format::SingleValue => self.ops(&[G(data[0])]),
            Format::Vec => self.vector(None, data),
            Format::Map if data.is_empty() => self.host("map_new"),
            Format::Map => {
                let mut fields = data;
                fields.sort_unstable_by_key(|&i| &def.fields[i as usize].0);
                let keys = self.names(fields.iter().map(|&i| &def.fields[i as usize].0));
                self.write_record(keys, &fields);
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
            self.host(name);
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
        self.host(name);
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

    fn lookup(&mut self, id: &str, inner: &Ty) {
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
        // The wire representation reserves Void for a missing element.
        // A present dynamic value can carry Void, even with a successful
        // bounds or membership check. Match the guard used by Some(value).
        if matches!(inner, Ty::Val | Ty::Result(..)) {
            let found = self.temp();
            self.ops(&[S(found), G(found), K(2), I::I64Eq]);
            self.trap_if();
            self.ops(&[G(found)]);
        }
        self.ops(&[I::Else, K(2), I::End]);
    }

    pub(super) fn adapter(&mut self, c: &Call) {
        let n = c.args.len() as u32;
        match &c.op {
            Op::Literal(s) => self.literal(&c.ret, s),
            Op::Data(bytes) => self.data(bytes, &c.ret),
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
            // Err is a tagged value until it crosses a contract boundary.
            // A local caller may still handle it with match.
            Op::Failure => self.ops(&[G(0)]),
            Op::Check => {
                self.check(0, &c.ret);
                self.ops(&[G(0)])
            }
            Op::Representation => self.ops(&[G(0)]),
            Op::IntCast => self.int_cast(&c.args[0], &c.ret),
            Op::Convert if c.ret.integer().is_some() && c.args[0].integer().is_some() => {
                self.convert_number(&c.args[0], &c.ret)
            }
            Op::Convert => {
                self.check(0, &c.ret);
                self.ops(&[G(0)])
            }
            Op::Wrap => {
                if matches!(c.ret, Ty::Result(..)) {
                    self.ops(&[G(0), K(255), I::I64And, K(3), I::I64Eq]);
                } else {
                    self.ops(&[G(0), K(2), I::I64Eq]);
                }
                self.trap_if();
                self.ops(&[G(0)]);
            }
            Op::Arithmetic(op) => self.arithmetic(op, &c.args[0]),
            Op::Optional(Optional::Narrow(t)) => self.convert_number(&c.args[0], t),
            Op::Optional(Optional::Arithmetic(op)) => self.arithmetic(op, &c.args[0]),
            Op::Optional(Optional::Lookup(id, t)) => self.lookup(id, t),
            Op::Host(id) => self.raw(id, c),
            Op::Storage(key, id) => self.storage(key, id, &c.ret),
            Op::Event(id) => self.event(id),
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
                    K(((*error as i64) << 32) | 3),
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
            Op::Pack(fields) if matches!(&c.ret, Ty::Named(n) if matches!(self.defs.types[n], Data::Struct(_))) =>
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
                self.checked(&c.ret)
            }
            // An Error carries its category in the low word (the contract
            // category is zero) and its code in the high word of a Val.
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
                if matches!(c.args[0], Ty::Result(..)) {
                    self.ops(&[G(0), K(255), I::I64And, K(3), I::I64Eq]);
                } else {
                    self.ops(&[G(0), K(2), I::I64Eq]);
                }
                if c.op == Op::IsSome {
                    self.ops(&[I::I32Eqz, I::I64ExtendI32U]);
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
