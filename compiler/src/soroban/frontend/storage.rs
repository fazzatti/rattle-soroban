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
    fn domain(self) -> i64 {
        match self {
            Self::Temporary => 0,
            Self::Persistent | Self::ExecutableRefs => 1,
            Self::Instance => 2,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Schema {
    entries: BTreeMap<String, Slot>,
    pub(super) typed: BTreeSet<String>,
    pub(super) symbol_maps: BTreeSet<i64>,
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

    fn id(&self, domain: Store) -> String {
        if domain == Store::ExecutableRefs {
            return "executable_refs[tag]".to_owned();
        }
        let prefix = ["temporary", "persistent", "instance"][domain.domain() as usize];
        match &self.layout {
            KeyLayout::Symbol(s) => format!("{prefix}[{s}]"),
            KeyLayout::Tagged(s) => format!("{prefix}[{s}/{}]", self.types.len()),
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
    pub(super) fn with_symbol_maps(self) -> Self {
        Self {
            symbol_maps: self.symbol_maps,
            ..Self::default()
        }
    }

    fn declare(&mut self, domain: Store, key: &Key, ty: Option<&Ty>) -> Res<String> {
        let dynamic = key.layout == KeyLayout::Direct && key.types == [Ty::Val];
        if domain != Store::ExecutableRefs
            && self.entries.values().any(|entry| {
                entry.domain == domain.domain()
                    && entry.layout != KeyLayout::Executable
                    && dynamic != (entry.layout == KeyLayout::Direct && entry.keys == [Ty::Val])
            })
        {
            return Err(
                "dynamic Val keys must be the only key type in their storage domain".into(),
            );
        }
        let id = key.id(domain);
        let entry = self.entries.entry(id.clone()).or_insert_with(|| Slot {
            layout: key.layout.clone(),
            domain: domain.domain(),
            keys: key.types.clone(),
            value: Ty::Val,
        });
        if entry.keys != key.types {
            return Err(format!("{id} has conflicting key types"));
        }
        if let Some(ty) = ty {
            ty.wire_safe()?;
            if !self.typed.insert(id.clone()) && &entry.value != ty {
                return Err(format!("{id} stores {:?}, got {ty:?}", entry.value));
            }
            entry.value = ty.clone();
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

fn type_args(m: &syn::ExprMethodCall, names: &types::Names) -> Res<Option<Ty>> {
    let Some(g) = &m.turbofish else {
        return Ok(None);
    };
    let args = g.args.iter().collect::<Vec<_>>();
    match args.as_slice() {
        [GenericArgument::Type(syn::Type::Infer(_)), GenericArgument::Type(value)]
            if m.method == "get" || m.method == "update" || m.method == "set" =>
        {
            Ok(Some(names.parse(value)?))
        }
        [GenericArgument::Type(syn::Type::Infer(_)), GenericArgument::Type(value), GenericArgument::Type(error)]
            if m.method == "try_update" =>
        {
            Ok(Some(Ty::Result(
                Box::new(names.parse(value)?),
                Box::new(names.parse(error)?),
            )))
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

    fn storage_key(&mut self, domain: Store, e: &E) -> Res<Key> {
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
            let tag = self.expr(e, Some(&Ty::String))?;
            let key = Key {
                layout: KeyLayout::Executable,
                types: vec![Ty::String],
                code: tag.code,
            };
            self.schema.declare(domain, &key, Some(&Ty::BytesN(32)))?;
            return Ok(key);
        }
        let mut value = self.expr(e, None)?;
        let binding = Key::binding(&value, &self.local_keys);
        if value.ty == Ty::Symbol
            && (binding.is_none() || self.schema.symbol_maps.contains(&domain.domain()))
        {
            self.schema.symbol_maps.insert(domain.domain());
            return Ok(Key {
                layout: KeyLayout::Direct,
                types: vec![Ty::Symbol],
                code: value.code,
            });
        }
        if let Some(mut key) = binding {
            if let Ty::Named(t) = &value.ty {
                self.schema.key_types.insert(t.clone());
            }
            if let [Step::Get(_)] = value.code.as_slice() {
                for (idx, ty) in key.types.iter().enumerate() {
                    key.code.extend(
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
                key.code = value.code;
            }
            return Ok(key);
        }
        // Bytes and BytesN have the same host tag. A proof must not
        // treat two representations of the same byte sequence as disjoint.
        if matches!(value.ty, Ty::BytesN(_)) {
            value = value.expect(&Ty::Bytes)?;
        }
        // Dynamic Val keys share a single slot and cannot coexist with
        // typed keys in this domain. Other key types have distinct tags.
        if !matches!(
            value.ty,
            Ty::Address
                | Ty::Val
                | Ty::Bool
                | Ty::String
                | Ty::Bytes
                | Ty::U32
                | Ty::I32
                | Ty::U64
                | Ty::I64
                | Ty::I128
                | Ty::U128
                | Ty::Timepoint
                | Ty::Duration
                | Ty::U256
                | Ty::I256
        ) {
            return Err(
                "use a Symbol, a known #[contracttype] enum variant or a scalar storage key".into(),
            );
        }
        Ok(Key {
            layout: KeyLayout::Direct,
            types: vec![value.ty],
            code: value.code,
        })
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
        let key = self.storage_key(domain, e)?;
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
        let ty = type_args(m, &self.defs.names)?;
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
                    Some(Ty::Option(t)) => Some(&**t),
                    _ => None,
                });
                self.read_storage(domain, e, hint)
            }
            "set" => {
                count("set", args.len(), 1)?;
                let key = self.storage_key(domain, e)?;
                // Each SDK set<K, V> infers V independently. Another call
                // on the same key cannot change an unsuffixed integer's tag.
                let mut v = self.expr(args[0], ty.as_ref())?;
                if let Some(id) = self.schema.typed.get(&key.id(domain)) {
                    v = v.expect(&self.schema.entries[id].value)?;
                }
                let id = self.schema.declare(domain, &key, Some(&v.ty))?;
                Ok(key.call(id, "set", vec![v], Ty::Void))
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
                let key = self.storage_key(domain, e)?;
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
        count(id, args.len(), usize::from(id == "unwrap_or"))?;
        let key = self.storage_key(domain, &get.args[0])?;
        let slot = key.id(domain);
        // The SDK infers get<K,V> from this call's type context or its
        // fallback. An independent write does not type an integer literal.
        let ty = type_args(get, &self.defs.names)?.or_else(|| hint.cloned());
        let fallback = args
            .first()
            .map(|e| self.expr(e, ty.as_ref()))
            .transpose()?;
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
        let optional = Ty::Option(Box::new(ty.clone()));
        optional.valid(self.defs)?;
        let slot = self.schema.declare(domain, &key, Some(&ty))?;
        // Fuse only when moving the eager fallback before the read is safe.
        // Otherwise perform the lookup first and always evaluate the fallback.
        match fallback {
            None if ty != Ty::Val => Ok(key.call(slot, "get", vec![], ty)),
            Some(v) if ty != Ty::Val && constant_default(&v) => {
                Ok(key.call(slot, "get_or", vec![v], ty))
            }
            other => {
                let lookup = key.call(slot, "lookup", vec![], optional);
                Ok(match other {
                    Some(v) => Expr::call(Op::Or, vec![lookup, v], ty),
                    None => Expr::call(Op::Unwrap, vec![lookup], ty),
                })
            }
        }
    }

    pub(super) fn read_storage(&mut self, domain: Store, e: &E, hint: Option<&Ty>) -> Res<Expr> {
        let key = self.storage_key(domain, e)?;
        let id = self.schema.declare(domain, &key, hint)?;
        if !self.schema.typed.contains(&id) {
            return Err(format!("cannot infer the value type of {id}. Add a type annotation or use get::<_, T>(&key)"));
        }
        let ty = Ty::Option(Box::new(self.schema.entries[&id].value.clone()));
        ty.valid(self.defs)?;
        Ok(key.call(id, "lookup", vec![], ty))
    }
}

fn constant_default(v: &Expr) -> bool {
    match v.code.as_slice() {
        [Step::Get(_)]
        | [Step::Call(Call {
            op: Op::Data(_) | Op::Literal(_) | Op::Pack(_),
            ..
        })] => true,
        [Step::Call(Call {
            op: Op::Host(name), ..
        })] => matches!(name.as_str(), "vec_new" | "map_new" | "bytes_new"),
        _ => false,
    }
}
