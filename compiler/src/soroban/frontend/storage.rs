//! Resolve the storage domain and the *serialized* key shape before lowering
//! a call. A bare Symbol, (Symbol,), and (Symbol, payload) are distinct keys.
//! Two Rust enums using an identical tag and payload share a ledger entry.
mod update;
use super::*;
use syn::GenericArgument;

/// The SDK exposes executable references separately, although they use
/// persistent ledger entries with a distinct host key tag.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Store {
    Temporary,
    Persistent,
    Instance,
    ExecutableRefs,
}

impl Store {
    // Storage V is an SDK IntoVal/TryFromVal payload. A local [u8; N]
    // serializes as Bytes. Option<[u8; N]> also admits a stored Void.
    // Executable references have their own fixed BytesN<32> API.
    fn byte_carrier(self, local: &Ty) -> Option<Ty> {
        if self == Self::ExecutableRefs {
            None
        } else {
            stored_bytes(local)
        }
    }

    fn domain(self) -> i64 {
        match self {
            Self::Temporary => 0,
            Self::Persistent | Self::ExecutableRefs => 1,
            Self::Instance => 2,
        }
    }
}

// Tuple conversions in env-common serialize and validate each field.
// Carry exact byte widths through storage, without admitting local arrays
// in the public ABI or changing SDK collection element types.
fn stored_bytes(local: &Ty) -> Option<Ty> {
    let Ty::Tuple(fields) = local else {
        return local.byte_carrier();
    };
    let fields = fields
        .iter()
        .map(|t| stored_bytes(t).unwrap_or_else(|| t.clone()))
        .collect();
    let wire = Ty::Tuple(fields);
    (wire != *local).then_some(wire)
}

// These are monotone inference facts. A dynamic Symbol aliases literals,
// a tuple or SDK vector can alias an enum, and a raw Val may be either.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Family {
    Symbols,
    Vectors,
    Any,
}

#[derive(Clone, Default)]
pub(super) struct Schema {
    entries: BTreeMap<String, Slot>,
    pub(super) typed: BTreeSet<String>,
    open: BTreeSet<(i64, Family)>,
    // A key can be used at more than one SDK value type. Keep a raw
    // word for that slot across inference passes. Every access still
    // carries the type requested by that particular Rust call.
    mixed: BTreeSet<String>,
    key_types: BTreeSet<String>,
}

#[derive(Clone)]
pub(super) struct Key {
    layout: KeyLayout,
    types: Vec<Ty>,
    code: Code,
}

impl Key {
    // Retain the known discriminant of an immutable let binding. Its payload
    // is read from the local, never by re-executing the original expression.
    pub(super) fn binding(v: &Expr, locals: &BTreeMap<u32, Self>) -> Option<Self> {
        match v.code.as_slice() {
            [Step::Get(i)] => locals.get(i).cloned(),
            [Step::Call(Call {
                op: Op::Data(data),
                ret: Ty::Symbol,
                ..
            })] => Some(Self {
                layout: KeyLayout::Symbol(String::from_utf8_lossy(data).into_owned()),
                types: vec![],
                code: vec![],
            }),
            [.., Step::Call(Call {
                op: Op::Variant(tag),
                args,
                ..
            })] => Some(Self {
                layout: KeyLayout::Tagged(tag.clone()),
                types: args.clone(),
                code: vec![],
            }),
            _ => None,
        }
    }

    fn direct(layout: KeyLayout, value: Expr) -> Self {
        Self {
            layout,
            types: vec![value.ty],
            code: value.code,
        }
    }

    // Recover exactly the wire payloads. A saved variant must not
    // evaluate its constructor or any of its arguments a second time.
    fn resolved(mut self, mut value: Expr) -> Self {
        if let [Step::Get(_)] = value.code.as_slice() {
            for (idx, ty) in self.types.iter().enumerate() {
                self.code.extend(
                    Expr::call(
                        Op::Field((idx + 1).to_string()),
                        vec![value.clone()],
                        ty.clone(),
                    )
                    .code,
                )
            }
        } else {
            value.code.pop();
            self.code = value.code;
        }
        self
    }

    // Use the same tuple constructor as the literal (tag, payload...).
    // The backend writes the same vector and the proof uses one value
    // for either spelling of a known enum variant.
    fn into_vector(self, name: &str) -> Expr {
        let mut code = Expr::call(Op::Data(name.as_bytes().to_vec()), vec![], Ty::Symbol).code;
        code.extend(self.code);
        let mut args = vec![Ty::Symbol];
        args.extend(self.types);
        let ty = Ty::Tuple(args.clone());
        code.push(Step::Call(Call {
            op: Op::Pack(vec![]),
            args,
            ret: ty.clone(),
        }));
        Expr { ty, code }
    }

    fn id(&self, domain: Store) -> String {
        if domain == Store::ExecutableRefs {
            return "executable_refs[tag]".to_owned();
        }
        let prefix = ["temporary", "persistent", "instance"][domain.domain() as usize];
        match &self.layout {
            KeyLayout::Symbol(s) => format!("{prefix}[{s}]"),
            KeyLayout::Tagged(s) => format!("{prefix}[{s}/{}]", self.types.len()),
            KeyLayout::Vector => format!("{prefix}[Vec key]"),
            KeyLayout::Map => format!("{prefix}[Map key]"),
            _ => format!("{prefix}[{:?} key]", self.types[0]),
        }
    }

    fn call(self, slot: String, method: &str, args: Vec<Expr>, ret: Ty) -> Expr {
        let mut types = self.types;
        let mut code = self.code;
        for arg in args {
            types.push(arg.ty);
            code.extend(arg.code);
        }
        code.push(Step::Call(Call {
            op: Op::Storage(slot, method.to_owned()),
            args: types,
            ret: ret.clone(),
        }));
        Expr { ty: ret, code }
    }
}

impl Schema {
    pub(super) fn families(&self) -> usize {
        self.open.len() + self.mixed.len()
    }

    pub(super) fn with_families(self) -> Self {
        Self {
            open: self.open,
            mixed: self.mixed,
            ..Self::default()
        }
    }

    fn declare(&mut self, domain: Store, key: &Key, ty: Option<&Ty>) -> Res<String> {
        let id = key.id(domain);
        let entry = self.entries.entry(id.clone()).or_insert_with(|| Slot {
            layout: key.layout.clone(),
            domain: domain.domain(),
            keys: key.types.clone(),
            value: Ty::Val,
        });
        if entry.keys != key.types {
            // Identically named enum variants with different Rust
            // payload types are both SDK vectors. Re-run every use of
            // this family with a single serialized key, as for tuples.
            self.open.insert((domain.domain(), Family::Vectors));
            return Err(format!("{id} has conflicting key types"));
        }
        if let Some(ty) = ty {
            ty.wire_safe()?;
            if !self.typed.insert(id.clone()) && &entry.value != ty {
                if domain == Store::ExecutableRefs {
                    return Err(format!("{id} stores {:?}, got {ty:?}", entry.value));
                }
                self.mixed.insert(id.clone());
            }
            entry.value = if self.mixed.contains(&id) {
                Ty::Val
            } else {
                ty.clone()
            };
        }
        Ok(id)
    }

    // Private key enums used only as storage discriminants do not change an
    // existing public contract spec. Keep any referenced by a wire type.
    pub(super) fn finish(self, defs: &mut Defs) {
        fn used(ty: &Ty, name: &str) -> bool {
            match ty {
                Ty::Named(n) => n == name,
                Ty::Tuple(fields) => fields.iter().any(|t| used(t, name)),
                Ty::Vec(t) | Ty::Option(t) => used(t, name),
                Ty::Map(k, v) | Ty::Result(k, v) => used(k, name) || used(v, name),
                _ => false,
            }
        }
        defs.hidden = self
            .key_types
            .into_iter()
            .filter(|n| {
                let fields = |f: &Fields| f.iter().any(|(_, t)| used(t, n));
                !defs
                    .functions
                    .values()
                    .any(|s| s.public && (fields(&s.args) || used(&s.ret, n)))
                    && !defs.events.values().any(|e| fields(&e.fields))
                    && !defs.types.values().any(|d| match d {
                        Data::Struct(f) | Data::TupleStruct(f) => fields(f),
                        Data::Union(variants) => variants.values().flatten().any(|t| used(t, n)),
                        _ => false,
                    })
            })
            .collect();
        defs.storage.extend(self.entries);
    }
}

// K, V and the callback's error E are independent parameters. In
// particular an inferred E must not erase an explicit V (or vice versa).
#[derive(Default)]
struct StorageTypes {
    key: Option<Ty>,
    value: Option<Ty>,
    error: Option<Ty>,
}

// Both K and set's V only require IntoVal. A read or update also
// requires TryFromVal, which cannot return a borrowed string or slice.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Key,
    Value,
}

pub(super) fn borrowed(t: &Ty) -> bool {
    match t {
        Ty::Text(_) | Ty::Slice(..) => true,
        Ty::Tuple(fields) => fields.iter().any(borrowed),
        Ty::Option(inner) => borrowed(inner),
        _ => false,
    }
}

// A range selects an unsized place. A single index can instead read
// an element which is already an &str or &[u8].
fn range_index(expr: &E) -> bool {
    matches!(expr, E::Index(i) if matches!(borrows::strip(&i.index), E::Range(_)))
}

fn option_path(p: &syn::TypePath) -> bool {
    p.qself.is_none() && p.path.segments.len() == 1 && p.path.segments[0].ident == "Option"
}

// Only local annotations and input-side SDK conversions opt into these
// references. The ABI and typed reads still use Names::parse directly.
pub(super) fn option_source(t: &syn::Type, names: &types::Names) -> Res<Ty> {
    match t {
        syn::Type::Path(p) if option_path(p) => input_annotation(t, names, 0),
        _ => names.parse(t),
    }
}

pub(super) fn input_annotation(t: &syn::Type, names: &types::Names, depth: u32) -> Res<Ty> {
    match t {
        syn::Type::Reference(r) if r.mutability.is_none() => match &*r.elem {
            syn::Type::Path(p) if p.path.is_ident("str") => Ok(Ty::Text(u32::MAX)),
            syn::Type::Slice(s) if names.parse(&s.elem)? == Ty::U8 => {
                Ok(Ty::Slice(Box::new(Ty::U8), u32::MAX))
            }
            _ => Err("borrowed SDK inputs must be &str or &[u8]".into()),
        },
        syn::Type::Tuple(t) if depth < 48 && (1..=13).contains(&t.elems.len()) => {
            let fields = t
                .elems
                .iter()
                .map(|t| input_annotation(t, names, depth + 1));
            Ok(Ty::Tuple(fields.collect::<Res<_>>()?))
        }
        syn::Type::Path(p) if depth < 48 && option_path(p) => {
            if let syn::PathArguments::AngleBracketed(g) = &p.path.segments[0].arguments {
                if let [GenericArgument::Type(
                    inner @ (syn::Type::Reference(_) | syn::Type::Tuple(_)),
                )] = g.args.iter().collect::<Vec<_>>().as_slice()
                {
                    return Ok(input_annotation(inner, names, depth + 1)?.optional());
                }
            }
            names.parse(t)
        }
        _ => names.parse(t),
    }
}

fn type_args(m: &syn::ExprMethodCall, names: &types::Names) -> Res<StorageTypes> {
    let Some(g) = &m.turbofish else {
        return Ok(StorageTypes::default());
    };
    let args = g.args.iter().collect::<Vec<_>>();
    let input = |t: &syn::Type| {
        if matches!(t, syn::Type::Infer(_)) {
            Ok(None)
        } else {
            input_annotation(t, names, 0).map(Some)
        }
    };
    let parse = |t: &syn::Type| {
        if matches!(t, syn::Type::Infer(_)) {
            Ok(None)
        } else {
            names.parse(t).map(Some)
        }
    };
    match args.as_slice() {
        [GenericArgument::Type(key), GenericArgument::Type(value)]
            if matches!(m.method.to_string().as_str(), "get" | "set" | "update") =>
        {
            Ok(StorageTypes {
                key: input(key)?,
                value: if m.method == "set" {
                    input(value)?
                } else {
                    parse(value)?
                },
                error: None,
            })
        }
        [GenericArgument::Type(key), GenericArgument::Type(value), GenericArgument::Type(error)]
            if m.method == "try_update" =>
        {
            Ok(StorageTypes {
                key: input(key)?,
                value: parse(value)?,
                error: parse(error)?,
            })
        }
        [GenericArgument::Type(key)]
            if matches!(
                m.method.to_string().as_str(),
                "has" | "remove" | "extend_ttl" | "extend_ttl_with_limits"
            ) =>
        {
            Ok(StorageTypes {
                key: input(key)?,
                ..StorageTypes::default()
            })
        }
        _ if m.method == "try_update" => {
            Err("use try_update::<K, V, E>(&key, callback), with _ for inferred types".into())
        }
        _ => Err("use get::<_, ValueType>(&key) to specify a stored value type".into()),
    }
}

impl Scope<'_> {
    // In clauses only, an unambiguous wire name is a shorthand for its
    // domain and key layout. Never choose one of two lookalike keys.
    pub(super) fn slot_info(&self, name: &str) -> Option<(String, &Slot)> {
        if let Some(slot) = self.defs.storage.get(name) {
            return Some((name.to_owned(), slot));
        }
        if !self.spec
            || self.names.contains_key(name)
            || self.literals.contains_key(name)
            || self.defs.constants.contains_key(name)
        {
            return None;
        }
        let mut matches = self.schema.entries.iter().filter(|(_, slot)| {
            matches!(&slot.layout, KeyLayout::Symbol(id) | KeyLayout::Tagged(id) if id == name)
        });
        let (id, slot) = matches.next()?;
        matches.next().is_none().then(|| (id.clone(), slot))
    }

    // BytesN and Bytes have one ledger tag, including within a tuple.
    fn key_field_converts(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Tuple(fields) => fields.iter().any(|t| self.key_field_converts(t)),
            Ty::Option(t) if borrowed(t) => true,
            Ty::Text(_) | Ty::BytesN(_) => true,
            Ty::Array(elem, _) | Ty::Slice(elem, _) => **elem == Ty::U8,
            _ => self.defs.guest_write(ty) || self.wire_shape(ty).is_some(),
        }
    }

    // An SDK IntoVal input can be a storage value or an explicitly
    // converted expression. Only ledger keys erase static byte widths.
    pub(super) fn sdk_value_input(&mut self, e: &E, ty: Option<&Ty>) -> Res<Expr> {
        self.storage_input(e, ty, Input::Value)
    }

    pub(super) fn sdk_value_wire(&mut self, value: Expr) -> Res<Expr> {
        self.storage_wire(value, Input::Value)
    }

    // Match borrowed leaves independently of their backing capacity.
    // A tuple literal still needs hints for the other leaves, e.g. the
    // unsigned integer in get::<(&str,u32),_>(&("balance", 1)).
    fn storage_input(&mut self, expr: &E, hint: Option<&Ty>, input: Input) -> Res<Expr> {
        fn compatible(t: &Ty, actual: &Ty) -> bool {
            match (t, actual) {
                (Ty::Text(_), Ty::Text(_)) => true,
                (Ty::Slice(a, _), Ty::Slice(b, _)) => a == b,
                (Ty::Option(a), Ty::Option(b)) => compatible(a, b),
                (Ty::Tuple(a), Ty::Tuple(b)) => {
                    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| compatible(a, b))
                }
                _ => t == actual,
            }
        }
        let Some(ty) = hint.filter(|t| borrowed(t)) else {
            return self.expr(expr, hint);
        };
        let name = match input {
            Input::Key => "key",
            Input::Value => "value",
        };
        let source = events::operand(expr).0;
        if let Ty::Option(inner) = ty {
            // Let Some coerce its contents at the expression site. A saved
            // option instead has a concrete backing length of its own.
            if let E::Call(c) = source {
                if path(&c.func).ok().as_deref().and_then(outcomes::variant) == Some("Some") {
                    count("Some", c.args.len(), 1)?;
                    let value = self.storage_input(&c.args[0], Some(inner), input)?;
                    let actual = value.ty.clone().optional();
                    return Ok(outcomes::wrap(value, &actual));
                }
            }
            if path(source).ok().as_deref().and_then(outcomes::variant) == Some("None") {
                return Ok(outcomes::absent(None, ty));
            }
        }
        if let (E::Tuple(items), Ty::Tuple(fields)) = (source, ty) {
            count(
                &format!("storage {name} tuple"),
                items.elems.len(),
                fields.len(),
            )?;
            let mut values = Vec::with_capacity(fields.len());
            for (item, expected) in items.elems.iter().zip(fields) {
                values.push(self.storage_input(item, Some(expected), input)?);
            }
            let tuple = Ty::Tuple(values.iter().map(|v| v.ty.clone()).collect());
            return Ok(Expr::call(Op::Pack(vec![]), values, tuple));
        }
        // Preserve slice coercions at the individual field site. A
        // previously bound tuple must already have the requested shape.
        let value = match (input, ty) {
            (Input::Value, Ty::Text(_)) => self.borrowed_text(expr)?,
            (Input::Value, Ty::Slice(t, _))
                if !matches!(source, E::Index(_)) || range_index(source) =>
            {
                self.native_slice(expr, (**t).clone())?
            }
            _ => self.expr(source, None)?,
        };
        if !compatible(ty, &value.ty) {
            let expected = match ty {
                Ty::Text(_) => "&str",
                Ty::Slice(..) => "&[u8]",
                Ty::Option(_) => "an Option matching the declared payload",
                _ if input == Input::Key => "a tuple matching the declared key fields",
                _ => "a tuple matching the declared value fields",
            };
            return Err(format!(
                "storage {name} expected {expected}, got {:?}",
                value.ty
            ));
        }
        Ok(value)
    }

    // IntoVal for a tuple converts each field independently. Evaluate
    // the complete Rust expression first, including any side effects.
    // A tuple already in its wire representation needs no projections.
    fn storage_wire(&mut self, value: Expr, input: Input) -> Res<Expr> {
        if self.defs.guest_write(&value.ty) {
            return self.convert_sdk(value, Ty::Val, false);
        }
        // Only keys erase a fixed width. A stored [u8; N] or BytesN<N>
        // keeps the exact width, even alongside a borrowed tuple field.
        if input == Input::Value && !borrowed(&value.ty) {
            let value = match stored_bytes(&value.ty) {
                Some(bytes) => self.storage_payload(value, &bytes)?,
                None => value,
            };
            return self.wire_value(value);
        }
        match &value.ty {
            Ty::Option(inner) if borrowed(inner) => {
                // A stored None is a present ledger entry containing Void.
                // Never project or convert a payload on that branch.
                let inner = inner.clone();
                let mut code = vec![];
                let item = self.save(value, &mut code);
                let field = self.storage_wire(outcomes::get(&item, &inner), input)?;
                let wire = field.ty.clone().optional();
                let some = outcomes::wrap(field, &wire);
                let none = outcomes::absent(None, &wire);
                Ok(pattern::append(
                    code,
                    expr::select(outcomes::present(&item), some, none),
                ))
            }
            Ty::Tuple(fields) if self.key_field_converts(&value.ty) => {
                let count = fields.len();
                let mut code = vec![];
                let tuple = self.save(value, &mut code);
                let mut parts = Vec::with_capacity(count);
                for i in 0..count {
                    let field = self.project(tuple.clone(), i.to_string())?;
                    parts.push(self.storage_wire(field, input)?);
                }
                let ty = Ty::Tuple(parts.iter().map(|v| v.ty.clone()).collect());
                Ok(pattern::append(
                    code,
                    Expr::call(Op::Pack(vec![]), parts, ty),
                ))
            }
            // Rust string slices and byte arrays have distinct wire tags
            // even when they contain identical UTF-8 bytes.
            Ty::Text(_) => value.expect(&Ty::String),
            Ty::BytesN(_) => value.expect(&Ty::Bytes),
            Ty::Array(elem, _) | Ty::Slice(elem, _) if **elem == Ty::U8 => {
                Ok(value.array_view(Ty::Bytes))
            }
            _ => self.wire_value(value),
        }
    }

    fn storage_key(&mut self, domain: Store, e: &E, explicit: Option<&Ty>) -> Res<Key> {
        self.storage_key_after_args(domain, e, explicit, None)
    }

    fn storage_key_after_args(
        &mut self,
        domain: Store,
        e: &E,
        explicit: Option<&Ty>,
        prefix: Option<&mut Code>,
    ) -> Res<Key> {
        if self
            .defs
            .storage
            .values()
            .any(|s| s.layout == KeyLayout::Declared || domain == Store::ExecutableRefs)
        {
            return Err(
                "use either SDK storage or static storage declarations in the same contract".into(),
            );
        }
        if domain == Store::ExecutableRefs {
            if explicit.is_some_and(|k| *k != Ty::String) {
                return Err("executable reference keys must be String".into());
            }
            let tag = self.expr(e, Some(&Ty::String))?;
            let key = Key {
                layout: KeyLayout::Executable,
                types: vec![Ty::String],
                code: tag.code,
            };
            self.schema.declare(domain, &key, Some(&Ty::BytesN(32)))?;
            return Ok(key);
        }
        let mut value = self.storage_input(e, explicit, Input::Key)?;
        // An SDK set evaluates both Rust arguments before either IntoVal
        // body runs. A guest key encoder may itself write to the ledger.
        if let Some(code) = prefix.filter(|_| self.defs.guest_write(&value.ty)) {
            value = self.save(value, code);
        }
        let mut value = self.storage_wire(value, Input::Key)?;
        value.ty.valid(self.defs)?;
        let binding = Key::binding(&value, &self.local_keys);
        let d = domain.domain();
        if let Ty::Named(name) = &value.ty {
            self.schema.key_types.insert(name.clone());
        }
        let family = match &value.ty {
            Ty::Val | Ty::Option(_) | Ty::Result(..) | Ty::MuxedAddress | Ty::Curve(_) => {
                Some(Family::Any)
            }
            Ty::Named(name) => match &self.defs.types[name] {
                Data::Union(_) if binding.is_some() => None,
                Data::Union(_) | Data::TupleStruct(_) => Some(Family::Vectors),
                Data::Enum(..) => Some(Family::Any),
                Data::Struct(_) => None,
            },
            Ty::Tuple(_) | Ty::Vec(_) => Some(Family::Vectors),
            Ty::Symbol if binding.is_none() => Some(Family::Symbols),
            _ => None,
        };
        if let Some(f) = family {
            self.schema.open.insert((d, f));
        }
        let raw = self.schema.open.contains(&(d, Family::Any));
        let vectors = self.schema.open.contains(&(d, Family::Vectors));
        if let Some(key) = binding {
            // A dynamic key in another domain never changes this layout.
            match &key.layout {
                KeyLayout::Tagged(tag) if raw || vectors => {
                    let name = tag.clone();
                    value =
                        self.storage_wire(key.resolved(value).into_vector(&name), Input::Key)?;
                }
                KeyLayout::Symbol(_) if raw || self.schema.open.contains(&(d, Family::Symbols)) => {
                }
                _ => return Ok(key.resolved(value)),
            }
        }
        // Boxing is a representation-preserving operation. In a mixed
        // domain use one shared slot so an arbitrary Val is never assumed
        // distinct from any typed key. Different domains remain disjoint.
        if raw {
            return Ok(Key::direct(KeyLayout::Direct, value.expect(&Ty::Val)?));
        }
        let map =
            matches!(&value.ty, Ty::Named(n) if matches!(self.defs.types[n], Data::Struct(_)));
        if map || matches!(value.ty, Ty::Map(..)) {
            return Ok(Key::direct(KeyLayout::Map, value.expect(&Ty::Val)?));
        }
        if matches!(value.ty, Ty::Tuple(_) | Ty::Vec(_) | Ty::Named(_)) {
            return Ok(Key::direct(KeyLayout::Vector, value.expect(&Ty::Val)?));
        }
        value.ty.wire_safe()?;
        Ok(Key::direct(KeyLayout::Direct, value))
    }

    pub(super) fn domain(&self, index: &syn::ExprIndex) -> Option<Store> {
        if !self.spec {
            return None;
        }
        let id = path(&index.expr).ok()?;
        if self.names.contains_key(&id) || self.defs.storage.contains_key(&id) {
            return None;
        }
        match id.as_str() {
            "instance" => Some(Store::Instance),
            "persistent" => Some(Store::Persistent),
            "temporary" => Some(Store::Temporary),
            "executable_refs" => Some(Store::ExecutableRefs),
            _ => None,
        }
    }

    pub(super) fn sdk_frame(&mut self, domain: Store, e: &E) -> Res<Expr> {
        let key = self.storage_key(domain, e, None)?;
        let id = self.schema.declare(domain, &key, None)?;
        Ok(key.call(id, "read", vec![], Ty::Void))
    }

    pub(super) fn storage_op(
        &mut self,
        domain: Store,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        if domain == Store::ExecutableRefs
            && !matches!(
                op.as_str(),
                "set" | "get" | "has" | "extend_ttl" | "extend_ttl_with_limits"
            )
        {
            return Err(format!("unsupported executable reference operation {op}"));
        }
        if matches!(op.as_str(), "update" | "try_update") {
            return self.update(domain, m, hint);
        }
        let StorageTypes {
            key: key_ty,
            value: ty,
            ..
        } = type_args(m, &self.defs.names)?;
        if domain == Store::Instance && op == "extend_ttl" {
            return self.call(
                "host::extend_current_contract_instance_and_code_ttl",
                m.args.iter().collect(),
                hint,
            );
        }
        if domain == Store::Instance && op == "extend_ttl_with_limits" {
            let mut inputs = vec![
                Expr::call(
                    Op::Host("get_current_contract_address".into()),
                    vec![],
                    Ty::Address,
                ),
                Expr::literal(
                    Ty::U32,
                    soroban_env_common::ContractTtlExtension::InstanceAndCode as u32,
                ),
            ];
            inputs.extend(self.many(
                &op,
                &m.args.iter().collect::<Args>(),
                &[Ty::U32, Ty::U32, Ty::U32],
            )?);
            return Ok(Expr::call(
                Op::Host("extend_contract_instance_and_code_ttl_v2".into()),
                inputs,
                Ty::Void,
            ));
        }
        let mut values = m.args.iter();
        let e = values.next().ok_or("storage access needs a key")?;
        let args = values.collect::<Args>();
        match op.as_str() {
            "get" => {
                count("get", args.len(), 0)?;
                let hint = ty.as_ref().or(match hint {
                    Some(Ty::Option(t) | Ty::LocalOption(t)) => Some(&**t),
                    _ => None,
                });
                self.read_storage(domain, e, hint, key_ty.as_ref())
            }
            "set" => {
                count("set", args.len(), 1)?;
                let mut prefix = vec![];
                let key =
                    self.storage_key_after_args(domain, e, key_ty.as_ref(), Some(&mut prefix))?;
                // Each SDK set<K, V> infers V independently. Another call
                // on the same key cannot change an unsuffixed integer's tag.
                let v = if domain == Store::ExecutableRefs {
                    let value = self.expr(args[0], ty.as_ref())?;
                    self.wire_value(value)?.expect(&Ty::BytesN(32))?
                } else {
                    // Strip exactly the SDK's outer &V before checking a
                    // borrowed V. The two references in &&bytes[..] have
                    // different jobs. The slice bounds execute only once.
                    let arg = borrows::strip(args[0]);
                    let source = match arg {
                        E::Reference(r) if r.mutability.is_none() => borrows::strip(&r.expr),
                        _ => arg,
                    };
                    let mut value = self.sdk_value_input(source, ty.as_ref())?;
                    if !prefix.is_empty() {
                        value = self.save(value, &mut prefix);
                    }
                    if matches!(value.ty, Ty::Text(_) | Ty::Slice(..))
                        && (range_index(source)
                            || (!matches!(arg, E::Reference(_)) && self.reference_depth(arg) < 2))
                    {
                        return Err("pass a shared reference to the borrowed storage value".into());
                    }
                    self.sdk_value_wire(value)?
                };
                let id = self.schema.declare(domain, &key, Some(&v.ty))?;
                Ok(pattern::append(
                    prefix,
                    key.call(id, "set", vec![v], Ty::Void),
                ))
            }
            _ => {
                let (op, n, ret) = match op.as_str() {
                    "has" => ("has", 0, Ty::Bool),
                    "remove" => ("remove", 0, Ty::Void),
                    "extend_ttl" => ("extend_ttl", 2, Ty::Void),
                    "extend_ttl_with_limits" if domain.domain() == 1 => {
                        ("extend_ttl_v2", 3, Ty::Void)
                    }
                    _ => return Err(format!("unsupported storage operation {op}")),
                };
                let key = self.storage_key(domain, e, key_ty.as_ref())?;
                let id = self.schema.declare(domain, &key, None)?;
                let args = self.many(op, &args, &vec![Ty::U32; n])?;
                Ok(key.call(id, op, args, ret))
            }
        }
    }

    pub(super) fn unwrap_storage(
        &mut self,
        domain: Store,
        get: &syn::ExprMethodCall,
        id: &str,
        args: Args,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        count("get", get.args.len(), 1)?;
        count(
            id,
            args.len(),
            usize::from(matches!(id, "unwrap_or" | "unwrap_or_else")),
        )?;
        let StorageTypes {
            key: key_ty,
            value: ty,
            ..
        } = type_args(get, &self.defs.names)?;
        let key = self.storage_key(domain, &get.args[0], key_ty.as_ref())?;
        let slot = key.id(domain);
        // The SDK infers get<K,V> from this call's type context or its
        // fallback. An independent write does not type an integer literal.
        // The fallback is evaluated as a Rust value even if the caller
        // supplies the storage type with get::<_, Record>(...).
        let ty = ty.as_ref().or(hint).map(|t| self.storage_local(t));
        // Lower an FnOnce exactly once. Its return type can supply V
        // even when the lookup is assigned to an unannotated binding.
        let lazy = matches!(id, "unwrap_or_else" | "unwrap_or_default");
        let fallback = match args.first() {
            Some(f) if lazy => Some(self.callback(f, vec![], false, ty.as_ref())?),
            Some(e) => Some(self.expr(e, ty.as_ref())?),
            None => None,
        };
        let ty = ty
            .or_else(|| fallback.as_ref().map(|f| f.ty.clone()))
            .or_else(|| {
                self.schema
                    .typed
                    .get(&slot)
                    .map(|s| self.schema.entries[s].value.clone())
            })
            .ok_or_else(|| {
                format!("cannot infer the value type of {slot}. Use get::<_, T>(&key)")
            })?;
        let fallback = if id == "unwrap_or_default" {
            Some(self.defs.default_value(&ty)?)
        } else {
            fallback
        };
        if self.defs.guest_read(&ty) && domain != Store::ExecutableRefs {
            // Complete the guest's TryFromVal on the hit path *before*
            // evaluating unwrap_or's eager argument. The decoder can have
            // effects or trap. No guest code runs for an absent entry.
            let id = self.schema.declare(domain, &key, Some(&Ty::Val))?;
            if let Some(other) = fallback {
                let lookup = key.call(id, "lookup", vec![], Ty::Val.optional());
                let decoded = self.decode_lookup(lookup, &Ty::Val, &ty)?;
                let mut code = vec![];
                let value = self.save(decoded, &mut code);
                let other = other.expect(&ty)?;
                let default = if lazy {
                    other
                } else {
                    self.save(other, &mut code)
                };
                return Ok(pattern::append(
                    code,
                    expr::select(
                        outcomes::present(&value),
                        outcomes::get(&value, &ty),
                        default,
                    ),
                ));
            }
            let raw = key.call(id, "get", vec![], Ty::Val);
            return self.convert_sdk(raw, ty, false);
        }
        let bytes = domain.byte_carrier(&ty);
        let local = bytes.as_ref().map(|_| ty.clone());
        let ty = bytes.or_else(|| self.wire_shape(&ty)).unwrap_or(ty);
        let optional = ty.clone().optional();
        optional.valid(self.defs)?;
        let slot = self.schema.declare(domain, &key, Some(&ty))?;
        // Fuse only a side-effect-free, allocation-free fallback. All
        // other paths must finish the lookup before running the fallback.
        match fallback {
            None => {
                let got = key.call(slot, "get", vec![], ty);
                match local {
                    Some(t) => self.storage_payload(got, &t),
                    None => Ok(got),
                }
            }
            Some(v) if v.ty == ty && combinators::allocation_free_default(&v) => {
                Ok(key.call(slot, "get_or", vec![v], ty))
            }
            Some(v) if lazy || outcomes::packed(&optional) || v.ty != ty => {
                let lookup = key.call(slot, "lookup", vec![], optional);
                let mut code = vec![];
                let item = self.save(lookup, &mut code);
                // Only unwrap_or evaluates a fallback on hits as well.
                let fallback = if lazy { v } else { self.save(v, &mut code) };
                Ok(pattern::append(
                    code,
                    expr::select(
                        outcomes::present(&item),
                        self.storage_payload(outcomes::get(&item, &ty), &fallback.ty)?,
                        fallback,
                    ),
                ))
            }
            Some(v) => {
                let lookup = key.call(slot, "lookup", vec![], optional);
                Ok(Expr::call(Op::Or, vec![lookup, v], ty))
            }
        }
    }

    fn storage_local(&self, ty: &Ty) -> Ty {
        if self.defs.forwards_val(ty) {
            ty.clone().local(self.defs)
        } else {
            self.defs
                .record_shape(ty, true)
                .unwrap_or_else(|| ty.clone())
        }
    }

    // Only an exact byte carrier may change representation this way.
    // The Option payload keeps its Void sentinel in either direction.
    fn storage_payload(&mut self, value: Expr, target: &Ty) -> Res<Expr> {
        if (*target == Ty::Val && self.defs.guest_write(&value.ty))
            || (value.ty == Ty::Val && self.defs.guest_read(target))
        {
            return self.convert_sdk(value, target.clone(), false);
        }
        if stored_bytes(&value.ty).as_ref() == Some(target)
            || stored_bytes(target).as_ref() == Some(&value.ty)
        {
            if let Ty::Tuple(fields) = target {
                // Retag only the exact byte leaves. Keep the projections
                // explicit in the source and decoded proof paths.
                let mut code = vec![];
                let tuple = self.save(value, &mut code);
                let mut items = Vec::with_capacity(fields.len());
                for (i, t) in fields.iter().enumerate() {
                    let field = self.project(tuple.clone(), i.to_string())?;
                    items.push(self.storage_payload(field, t)?);
                }
                return Ok(pattern::append(
                    code,
                    Expr::call(Op::Pack(vec![]), items, target.clone()),
                ));
            }
            return Ok(value.array_view(target.clone()));
        }
        self.coerce_presence(value, target)
    }

    // A lookup of Option<Val> or Option<[u8; N]> can be absent or
    // can contain a stored Void. Test physical presence before decoding
    // the inner SDK value. Never reinterpret the outer pair as a word.
    fn decode_lookup(&mut self, lookup: Expr, wire: &Ty, local: &Ty) -> Res<Expr> {
        let optional = local.clone().optional();
        if local.fixed_bytes().as_ref() == Some(wire) && lookup.ty == wire.clone().optional() {
            // Both Options use the same Void sentinel. The storage
            // adapter already checked the tag and N on the present arm.
            return Ok(lookup.array_view(optional));
        }
        if !self.defs.guest_read(local)
            && !self.defs.forwards_val(wire)
            && stored_bytes(local).as_ref() != Some(wire)
        {
            return self.coerce_presence(lookup, &optional);
        }
        let mut code = vec![];
        let item = self.save(lookup, &mut code);
        let decoded = self.storage_payload(outcomes::get(&item, wire), local)?;
        let yes = outcomes::wrap(decoded, &optional);
        let no = outcomes::absent(None, &optional);
        Ok(pattern::append(
            code,
            expr::select(outcomes::present(&item), yes, no),
        ))
    }

    fn storage_carrier(&self, domain: Store, ty: &Ty) -> Option<Ty> {
        if domain != Store::ExecutableRefs && self.defs.guest_read(ty) {
            return Some(Ty::Val);
        }
        domain.byte_carrier(ty).or_else(|| self.wire_shape(ty))
    }

    pub(super) fn read_storage(
        &mut self,
        domain: Store,
        e: &E,
        hint: Option<&Ty>,
        key_ty: Option<&Ty>,
    ) -> Res<Expr> {
        let key = self.storage_key(domain, e, key_ty)?;
        let wire = hint.and_then(|ty| self.storage_carrier(domain, ty));
        let requested = wire.as_ref().or(hint);
        let id = self.schema.declare(domain, &key, requested)?;
        if !self.schema.typed.contains(&id) {
            return Err(format!("cannot infer the value type of {id}. Add a type annotation or use get::<_, T>(&key)"));
        }
        let wire = requested.unwrap_or(&self.schema.entries[&id].value).clone();
        let ty = wire.clone().optional();
        ty.valid(self.defs)?;
        let lookup = key.call(id, "lookup", vec![], ty);
        if let Some(local) =
            hint.filter(|t| self.defs.guest_read(t) || stored_bytes(t).as_ref() == Some(&wire))
        {
            self.decode_lookup(lookup, &wire, local)
        } else if !self.spec && self.defs.forwards_val(&wire) {
            self.decode_lookup(lookup, &wire, &self.storage_local(&wire))
        } else {
            Ok(lookup)
        }
    }
}
