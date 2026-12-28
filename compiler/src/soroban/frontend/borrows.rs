//! Scoped borrows of local values. There are no guest pointers here.
//! Each write to a borrowed component reconstructs its owning value at
//! that statement, including before a branch, a return or a loop exit.
use super::*;
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;

#[derive(Clone)]
pub(super) struct Place {
    pub slot: u32,
    part: Part,
}

#[derive(Clone)]
enum Part {
    Whole,
    Boxed(Box<Place>, Ty),
    Field(String),
    Variant(String, usize),
    Element(Expr),
    Tree(u32),
    Entry(u32, u32),
    Priority(u32),
    // Nested accesses retain the root slot for alias checks and a
    // snapshot for reconstructing all untouched siblings on writeback.
    NestedField(Box<(Place, Expr, String)>),
    NestedElement(Box<(Place, Expr, Expr)>),
    Window(u32, u32),
    // Unique bounds of a mutable slice binding. These may advance
    // independently of references to already detached elements.
    Cursor(u32, u32),
    Rows(u32, u32),
    Flat,
    Success,
    Failure,
}

impl Place {
    pub(super) fn whole(slot: u32) -> Self {
        Self {
            slot,
            part: Part::Whole,
        }
    }

    pub(super) fn boxed(self, ty: &Ty) -> Self {
        Self {
            slot: self.slot,
            part: Part::Boxed(Box::new(self), ty.clone()),
        }
    }

    pub(super) fn success(slot: u32) -> Self {
        Self {
            slot,
            part: Part::Success,
        }
    }

    pub(super) fn failure(slot: u32) -> Self {
        Self {
            slot,
            part: Part::Failure,
        }
    }

    pub(super) fn element(slot: u32, index: Expr) -> Self {
        Self {
            slot,
            part: Part::Element(index),
        }
    }

    pub(super) fn variant(slot: u32, name: String, index: usize) -> Self {
        Self {
            slot,
            part: Part::Variant(name, index),
        }
    }

    pub(super) fn priority_item(&self) -> Option<u32> {
        match self.part {
            Part::Priority(item) => Some(item),
            _ => None,
        }
    }

    pub(super) fn priority(slot: u32, current: u32) -> Self {
        Self {
            slot,
            part: Part::Priority(current),
        }
    }

    pub(super) fn entry(slot: u32, owner: u32, key: u32) -> Self {
        Self {
            slot,
            part: Part::Entry(owner, key),
        }
    }

    pub(super) fn tree(slot: u32, key: u32) -> Self {
        Self {
            slot,
            part: Part::Tree(key),
        }
    }

    pub(super) fn position(&self) -> Option<Expr> {
        match &self.part {
            Part::Whole => Some(slices::num(0)),
            Part::Cursor(lo, _) | Part::Window(lo, _) => Some(Expr::one(Ty::U32, Step::Get(*lo))),
            Part::Element(pos) => Some(pos.clone()),
            _ => None,
        }
    }

    pub(super) fn cursor(&self) -> Option<(u32, u32)> {
        if let Part::Cursor(start, end) = self.part {
            Some((start, end))
        } else {
            None
        }
    }

    pub(super) fn rows(slot: u32, lo: u32, hi: u32) -> Self {
        Self {
            slot,
            part: Part::Rows(lo, hi),
        }
    }
    pub(super) fn window(slot: u32, start: u32, end: u32) -> Self {
        Self {
            slot,
            part: Part::Window(start, end),
        }
    }

    // Two disjoint fields of one record can be written in a single pack.
    pub(super) fn fields<'a>(&'a self, other: &'a Self) -> Option<(&'a str, &'a str)> {
        match (&self.part, &other.part) {
            (Part::Field(a), Part::Field(b)) if a != b => Some((a, b)),
            _ => None,
        }
    }

    pub(super) fn store(&self, scope: &mut Scope<'_>, value: Expr, code: &mut Code) {
        let base = scope.get(self.slot);
        let updated = match &self.part {
            Part::Whole => value,
            Part::Boxed(parent, ty) => {
                return parent.store(scope, value.array_view(ty.clone()), code)
            }
            Part::Success => boxed::update(base, |v| outcomes::wrap(value, &v.ty)),
            Part::Failure => boxed::update(base, |v| outcomes::absent(Some(value), &v.ty)),
            Part::Field(key) => scope.replace_member(base, key, value),
            Part::Variant(name, index) => {
                boxed::update(base, |v| scope.replace_payload(v, name, *index, value))
            }
            Part::Element(index) => boxed::update(base, |v| arrays::put(v, index.clone(), value)),
            Part::Tree(key) => trees::put(&base, scope.get(*key), value),
            Part::Entry(owner, key) => return Self::tree(*owner, *key).store(scope, value, code),
            Part::Priority(item) => {
                code.extend(value.code);
                code.push(Step::Set(*item));
                code.extend(scope.heap_repairs[item].repair.clone());
                scope.write_back(self.slot, code);
                return;
            }
            Part::NestedField(field) => {
                let (parent, record, key) = field.as_ref();
                let updated = scope.replace_member(record.clone(), key, value);
                return parent.store(scope, updated, code);
            }
            Part::NestedElement(item) => {
                let (parent, array, index) = item.as_ref();
                return parent.store(
                    scope,
                    arrays::put(array.clone(), index.clone(), value),
                    code,
                );
            }
            Part::Rows(start, end) => scope.replace_slice(
                &base,
                scope.get(*start),
                scope.get(*end),
                slices::rows::flatten(&value),
            ),
            Part::Flat => slices::rows::group(&value, &base.ty, arrays::len(&base)),
            Part::Window(start, end) if matches!(value.ty, Ty::Text(_)) => {
                let ty = base.ty.clone();
                let backing = if matches!(ty, Ty::Text(_) | Ty::OwnedText) {
                    text::data(base).unwrap()
                } else {
                    base
                };
                let replaced = scope.replace_slice(
                    &backing,
                    scope.get(*start),
                    scope.get(*end),
                    text::data(value).unwrap(),
                );
                if matches!(ty, Ty::Text(_) | Ty::OwnedText) {
                    replaced.array_view(ty)
                } else {
                    replaced
                }
            }
            Part::Window(start, end) | Part::Cursor(start, end) => boxed::update(base, |v| {
                scope.replace_slice(&v, scope.get(*start), scope.get(*end), value)
            }),
        };
        code.extend(updated.code);
        code.push(Step::Set(self.slot));
        scope.write_back(self.slot, code);
    }
}

// End exclusive access at the last statement that can use the binding.
// Include macro arguments. A local redeclaration shadows the binding
// only after its initializer and any diverging fallback have run.
pub(super) fn mentions(tokens: TokenStream, name: &str) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(id) => id == name,
        TokenTree::Group(group) => mentions(group.stream(), name),
        _ => false,
    })
}

pub(super) fn binds(pat: &syn::Pat, name: &str) -> bool {
    use syn::visit::{self, Visit};
    struct Shadow<'a>(&'a str, bool);
    impl<'ast> Visit<'ast> for Shadow<'_> {
        fn visit_pat_ident(&mut self, id: &'ast syn::PatIdent) {
            self.1 |= id.ident == self.0;
            visit::visit_pat_ident(self, id);
        }
    }
    let mut binding = Shadow(name, false);
    binding.visit_pat(pat);
    binding.1
}

pub(super) fn last_use(statements: &[syn::Stmt], name: &str) -> usize {
    let mut last = 0;
    for (i, stmt) in statements.iter().enumerate().skip(1) {
        if !mentions(stmt.to_token_stream(), name) {
            continue;
        }
        if let syn::Stmt::Local(local) = stmt {
            if binds(&local.pat, name) {
                if local.init.as_ref().is_some_and(|init| {
                    mentions(init.expr.to_token_stream(), name)
                        || init
                            .diverge
                            .as_ref()
                            .is_some_and(|(_, e)| mentions(e.to_token_stream(), name))
                }) {
                    last = i;
                }
                break;
            }
        }
        last = i;
    }
    last
}

pub(super) fn strip(mut expr: &E) -> &E {
    while let E::Paren(p) = expr {
        expr = &p.expr;
    }
    expr
}

impl Scope<'_> {
    pub(super) fn get(&self, slot: u32) -> Expr {
        Expr::one(self.locals[slot as usize].clone(), Step::Get(slot))
    }

    // If a child is reborrowed, the original owner remains exclusively
    // held at least as long as the child, even after the parent name's
    // final lexical use. A loan from a surrounding block ends there.
    pub(super) fn release_after(
        &self,
        pending: &mut BTreeMap<u32, usize>,
        mut slot: u32,
        end: usize,
    ) {
        let last = pending.entry(slot).or_default();
        *last = (*last).max(end);
        while let Some(parent) = self
            .aliases
            .get(&slot)
            .map(|p| p.slot)
            .or_else(|| self.guards.get(&slot).map(|g| g.owner))
            .or_else(|| self.entries.get(&slot).map(|h| h.owner))
        {
            slot = parent;
            if let Some(last) = pending.get_mut(&slot) {
                *last = (*last).max(end);
            }
        }
        if let Some(owner) = self.spare_owner(slot) {
            self.release_after(pending, owner, end);
        }
    }

    pub(super) fn schedule_loans(
        &self,
        base: u32,
        stmts: &[syn::Stmt],
        i: usize,
        release: &mut BTreeMap<u32, usize>,
    ) {
        for (key, &(id, _)) in &self.names {
            if id >= base && self.guards.contains_key(&id) {
                let last = last_use(&stmts[i..], key);
                self.release_after(release, id, i + last + 1);
            } else if let Some(place) = self.aliases.get(&id).filter(|_| id >= base) {
                let last = last_use(&stmts[i..], key);
                self.release_after(release, place.slot, i + last + 1);
            }
        }
    }

    pub(super) fn available(&self, slot: u32) -> Res<()> {
        self.vector_available(slot)?;
        if self
            .aliases
            .get(&slot)
            .and_then(Place::priority_item)
            .is_some_and(|item| self.heap_repairs[&item].taken)
        {
            return Err("this PeekMut has already been consumed".into());
        }
        if self.loaned.contains(&slot) || self.guards.values().any(|g| g.reserves(slot)) {
            return Err("local is already mutably borrowed".into());
        }
        Ok(())
    }

    pub(super) fn writable(&self, expr: &E) -> Res<u32> {
        let name = path(strip(expr))?;
        let Some(&(slot, mutable)) = self.names.get(&name) else {
            return Err(format!("unknown local {name}"));
        };
        self.available(slot)?;
        if !mutable {
            return Err(format!("borrowing {name} needs a mutable local"));
        }
        Ok(slot)
    }

    pub(super) fn write_back(&mut self, slot: u32, code: &mut Code) {
        if let Some(place) = self.aliases.get(&slot).cloned() {
            let value = self.get(slot);
            place.store(self, value, code);
        }
    }

    pub(super) fn bind_borrow(
        &mut self,
        id: &syn::Ident,
        place: Place,
        input: Expr,
        code: &mut Code,
    ) -> Res<()> {
        let slot = self.bind(&id.to_string(), input.ty, true)?;
        self.references.insert(slot, 1);
        self.loaned.insert(place.slot);
        if let Some(owner) = self.spare_owner(place.slot) {
            self.loaned.insert(owner);
        }
        self.aliases.insert(slot, place);
        code.extend(input.code);
        code.push(Step::Set(slot));
        Ok(())
    }

    // Return the initializer and its location separately. Evaluating an
    // index or an eager default is an effect that must happen exactly once.
    pub(super) fn mutable_place(&mut self, arg: &E) -> Res<(Place, Expr)> {
        if let Some(pair) = self.access(arg)? {
            return Ok(pair);
        }
        if let Ok(slot) = self.writable(arg) {
            if self.aliases.contains_key(&slot) {
                return Ok((
                    Place {
                        slot,
                        part: Part::Whole,
                    },
                    self.get(slot),
                ));
            }
        }
        Err("pass &mut local or a mutable reference to mem".into())
    }

    fn parent_place(&mut self, expr: &E, code: &mut Code) -> Res<(Place, Expr)> {
        let (place, value) = match strip(expr) {
            E::MethodCall(_) | E::Reference(_) | E::Try(_) => self.mutable_place(expr)?,
            _ => self.mutable_place(&syn::parse_quote!(&mut #expr))?,
        };
        Ok((place, self.save(value, code)))
    }

    pub(super) fn access(&mut self, expr: &E) -> Res<Option<(Place, Expr)>> {
        if let Some(owner) = self.sdk_word_view(expr, true) {
            let slot = self.writable(owner)?;
            if self.locals[slot as usize] == Ty::Error {
                return Err("an Error::as_mut view cannot escape. Assign *error.as_mut() = Val::from(an_error) directly".into());
            }
            return Ok(Some((Place::whole(slot), self.get(slot))));
        }
        if let Some(pair) = self.guard_access(expr)? {
            return Ok(Some(pair));
        }
        if let Some(pair) = self.pin_access(expr)? {
            return Ok(Some(pair));
        }
        match strip(expr) {
            E::Field(f) => self.selection_field(f),
            E::Reference(r) if r.mutability.is_some() => {
                let (base, part) = match strip(&r.expr) {
                    E::Field(f) if !matches!(strip(&f.base), E::Path(_)) => {
                        let mut code = vec![];
                        let (parent, base) = self.parent_place(&f.base, &mut code)?;
                        let key = f.member.to_token_stream().to_string();
                        let value = self.project(base.clone(), key.clone())?;
                        let place = Place {
                            slot: parent.slot,
                            part: Part::NestedField(Box::new((parent, base, key))),
                        };
                        return Ok(Some((place, pattern::append(code, value))));
                    }
                    E::Field(f) => (
                        &*f.base,
                        Part::Field(f.member.to_token_stream().to_string()),
                    ),
                    E::Index(ix) => {
                        let mut code = vec![];
                        let (parent, base) = if matches!(strip(&ix.expr), E::Path(_))
                            || matches!(&*ix.index, E::Range(_))
                        {
                            let slot = self.writable(&ix.expr)?;
                            (Place::whole(slot), self.get(slot))
                        } else {
                            self.parent_place(&ix.expr, &mut code)?
                        };
                        let slot = parent.slot;
                        if let (Ty::Text(_) | Ty::OwnedText, E::Range(r)) =
                            (&base.ty, ix.index.as_ref())
                        {
                            let (part, b) = self.text_window(slot, r, false)?;
                            return Ok(Some((Place::window(slot, b.start, b.end), part)));
                        }
                        let (parent, base) = boxed::peel_place(parent, base);
                        base.ty
                            .sequence()
                            .ok_or("borrow an element of a local array")?;
                        if let E::Range(range) = ix.index.as_ref() {
                            let bounds = self.slice_range(range, &base, &mut code)?;
                            let value = bounds.read(base, false, &mut code);
                            return Ok(Some((
                                Place::window(slot, bounds.start, bounds.end),
                                pattern::append(code, value),
                            )));
                        }
                        let pos = self.expr(&ix.index, Some(&Ty::U32))?;
                        let pos = self.save(pos, &mut code);
                        arrays::guard(&mut code, &pos, &base);
                        let item = arrays::item(base.clone(), pos.clone());
                        let place = if matches!(parent.part, Part::Whole) {
                            Place::element(slot, pos)
                        } else {
                            Place {
                                slot,
                                part: Part::NestedElement(Box::new((parent, base, pos))),
                            }
                        };
                        return Ok(Some((place, pattern::append(code, item))));
                    }
                    E::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => {
                        if self.derefs_box(&u.expr) {
                            return self.boxed_place(&u.expr).map(Some);
                        }
                        if let Some(place) = self.access(&u.expr)? {
                            return Ok(Some(place));
                        }
                        let slot = self.writable(&u.expr)?;
                        if !self.aliases.contains_key(&slot) {
                            return Err(
                                "cannot reborrow a value without a mutable reference".into()
                            );
                        }
                        (&*u.expr, Part::Whole)
                    }
                    x => (x, Part::Whole),
                };
                let slot = self.writable(base)?;
                let mut value = self.get(slot);
                if let Part::Field(key) = &part {
                    value = self.project(value, key.clone())?;
                }
                Ok(Some((Place { slot, part }, value)))
            }
            E::MethodCall(m) => {
                let op = m.method.to_string();
                match op.as_str() {
                    "as_mut" if self.box_view(m).is_some() => {
                        self.boxed_place(&m.receiver).map(Some)
                    }
                    "encode_utf8" | "encode_utf16" if !m.args.is_empty() => {
                        self.encode_scalar(m).map(Some)
                    }
                    "write" | "write_copy_of_slice" | "write_clone_of_slice" => {
                        self.scratch_write(m)
                    }
                    "into_remainder" => {
                        if let E::MethodCall(source) = strip(&m.receiver) {
                            if iterators::chunks::source(source) {
                                let (owner, value) = self.chunk_remainder(source, m)?;
                                return Ok(owner.map(|p| (p, value)));
                            }
                        }
                        Ok(None)
                    }
                    "as_flattened_mut" => {
                        let (owner, value) = self.flattened_view(m, true)?;
                        Ok(Some((
                            Place {
                                slot: owner.unwrap(),
                                part: Part::Flat,
                            },
                            value,
                        )))
                    }
                    "push_mut" | "insert_mut" | "push_front_mut" | "push_back_mut"
                    | "make_contiguous" => self.inserted_element(m),
                    "or_insert" | "or_insert_with" | "or_insert_with_key" | "or_default"
                    | "get_mut" | "into_mut" => self.tree_entry(m),
                    "leak" if m.turbofish.is_none() => self.leak_text(m).map(Some),
                    "as_mut_str" if m.args.is_empty() && m.turbofish.is_none() => {
                        let slot = self.writable(&m.receiver)?;
                        let v = self.get(slot).expect(&Ty::OwnedText)?;
                        let mut code = vec![];
                        let lo = self.save_position(slices::num(0), &mut code);
                        let hi =
                            self.save_position(arrays::len(&text::data(v.clone())?), &mut code);
                        Ok(Some((
                            Place::window(slot, lo, hi),
                            pattern::append(code, owned_text::view(v)),
                        )))
                    }
                    "as_mut_slice" if m.args.is_empty() && m.turbofish.is_none() => {
                        let slot = self.writable(&m.receiver)?;
                        let base = self.get(slot);
                        if let Ty::HeapVec(t) = &base.ty {
                            let ty = Ty::Slice(t.clone(), u32::MAX);
                            let mut code = vec![];
                            let lo = self.save_position(slices::num(0), &mut code);
                            let hi = self.save_position(arrays::len(&base), &mut code);
                            return Ok(Some((
                                Place::window(slot, lo, hi),
                                pattern::append(code, base.array_view(ty)),
                            )));
                        }
                        if base.ty.array().is_none() {
                            return Ok(None);
                        }
                        Ok(Some((
                            Place {
                                slot,
                                part: Part::Whole,
                            },
                            base,
                        )))
                    }
                    "insert" if self.stored_entry(&m.receiver).is_some() => self.tree_entry(m),
                    "insert" | "get_or_insert" | "get_or_insert_default" | "get_or_insert_with" => {
                        let Ok(name) = path(strip(&m.receiver)) else {
                            return Ok(None);
                        };
                        let Some(&(slot, _)) = self.names.get(&name) else {
                            return Ok(None);
                        };
                        if !matches!(
                            self.locals[slot as usize],
                            Ty::Option(_) | Ty::LocalOption(_)
                        ) {
                            return Ok(None);
                        }
                        let input = self.expr(expr, None)?;
                        Ok(Some((Place::success(slot), input)))
                    }
                    "unwrap" | "expect" | "unwrap_err" | "expect_err" => {
                        if let Some((input, mode)) = self.mutable_item(&m.receiver)? {
                            if matches!(mode, views::View::Disjoint(_)) {
                                if op.ends_with("_err") {
                                    return Ok(None);
                                }
                                return Err(
                                    "destructure the disjoint references into an array pattern"
                                        .into(),
                                );
                            }
                            if op.ends_with("_err") && matches!(mode, views::View::Window(..)) {
                                return Ok(None);
                            }
                            let value = self.method(input, &op, m.args.iter().collect(), None)?;
                            return Ok(Some((mode.place(false).unwrap(), value)));
                        }
                        let Some((root, true)) = views::view(&m.receiver)? else {
                            return Ok(None);
                        };
                        let slot = self.writable(root)?;
                        let base = self.get(slot);
                        if outcomes::parts(&base.ty).is_none() {
                            return Err("as_mut needs an Option or Result".into());
                        }
                        let value = self.method(base, &op, m.args.iter().collect(), None)?;
                        let part = if op.ends_with("_err") {
                            Part::Failure
                        } else {
                            Part::Success
                        };
                        Ok(Some((Place { slot, part }, value)))
                    }
                    _ => Ok(None),
                }
            }
            _ => Ok(None),
        }
    }

    pub(super) fn borrow_local(
        &mut self,
        local: &syn::Local,
        stmts: &[syn::Stmt],
        code: &mut Code,
    ) -> Res<Option<(u32, usize)>> {
        let Some(init) = &local.init else {
            return Ok(None);
        };
        if self.spec || init.diverge.is_some() {
            return Ok(None);
        }
        let (pat, ty) = match &local.pat {
            syn::Pat::Type(p) => (&*p.pat, Some(&*p.ty)),
            p => (p, None),
        };
        let syn::Pat::Ident(id) = pat else {
            return Ok(None);
        };
        let Some((mut place, mut value)) = self.access(&init.expr)? else {
            return Ok(None);
        };
        if let Some(ty) = ty {
            let matches_type = match ty {
                syn::Type::Reference(t) if t.mutability.is_some() => match &*t.elem {
                    syn::Type::Slice(s) => {
                        matches!(value.ty.sequence(), Some((inner,_)) if *inner==self.local_type(&s.elem)?)
                    }
                    syn::Type::Path(t) if t.path.is_ident("str") => matches!(value.ty, Ty::Text(_)),
                    other => self.local_type(other)? == value.ty,
                },
                _ => false,
            };
            if !matches_type {
                return Err("annotate this local with its &mut type".into());
            }
        }
        if id.mutability.is_some() {
            let as_slice = matches!(ty,Some(syn::Type::Reference(t)) if matches!(&*t.elem,syn::Type::Slice(_)))
                || matches!(views::slice(borrows::strip(&init.expr)), Some((_, true)));
            if let Some((t, n)) = value.ty.array().filter(|_| as_slice) {
                let slice = Ty::Slice(Box::new(t.clone()), n);
                value = value.array_view(slice);
            }
            if matches!(value.ty, Ty::Slice(..)) {
                place.part = match place.part {
                    Part::Window(lo, hi) => Part::Cursor(lo, hi),
                    Part::Whole => {
                        value = self.save(value, code);
                        let start = self.save_position(slices::num(0), code);
                        let end = self.save_position(arrays::len(&value), code);
                        Part::Cursor(start, end)
                    }
                    other => other,
                };
            }
        }
        let root = place.slot;
        let fixed = place.priority_item().is_some() && id.mutability.is_none();
        self.bind_borrow(&id.ident, place, value, code)?;
        if fixed {
            self.names.get_mut(&id.ident.to_string()).unwrap().1 = false;
        }
        Ok(Some((root, last_use(stmts, &id.ident.to_string()))))
    }

    pub(super) fn indirect_assignment(
        &mut self,
        lhs: &E,
        rhs: &E,
        op: Option<&str>,
    ) -> Res<Option<Expr>> {
        let E::Unary(u) = strip(lhs) else {
            return Ok(None);
        };
        if !matches!(u.op, syn::UnOp::Deref(_)) {
            return Err("invalid assignment target".into());
        }
        if op.is_none() {
            if let Some(assignment) = self.sdk_word_assignment(&u.expr, rhs)? {
                return Ok(Some(assignment));
            }
        }
        let (place, initial) = if self.derefs_box(&u.expr) {
            self.boxed_place(&u.expr)?
        } else if let Some(p) = self.access(&u.expr)? {
            p
        } else {
            let slot = self.writable(&u.expr)?;
            if !self.aliases.contains_key(&slot) {
                return Err("assignment through * requires a mutable reference".into());
            }
            (
                Place {
                    slot,
                    part: Part::Whole,
                },
                self.get(slot),
            )
        };
        let wanted = if matches!(op, Some("<<" | ">>")) {
            &Ty::U32
        } else {
            &initial.ty
        };
        let mut code = vec![];
        let next = self.assign_operand(rhs, wanted, op)?;
        let capacity = self.replace_capacity(place.slot, rhs, &next)?;
        let next = if assignment::place_first(op, &initial.ty, &next.ty) {
            next
        } else {
            self.save(next, &mut code)
        };
        let value = if let Some(op) = op {
            // Resolve the place before its owner is read for writeback.
            // For *v.insert_mut(i, x) += y this also captures i once and
            // ensures the update applies to the vector after insertion.
            let initial = if matches!(initial.code.as_slice(), [Step::Get(_)]) {
                initial
            } else {
                self.save(initial, &mut code)
            };
            self.compound_op(op, initial, next)?
        } else {
            // Evaluating the left-hand side can insert an item or trap,
            // even when its previous value will be discarded.
            code.extend(initial.code);
            code.push(Step::Drop);
            next
        };
        place.store(self, value, &mut code);
        if let Some((id, cap)) = capacity {
            slices::assign(&mut code, id, cap);
        }
        Ok(Some(pattern::append(code, Expr::void())))
    }

    pub(super) fn deref_mutable(&mut self, e: &E) -> Res<Option<Expr>> {
        Ok(self.access(e)?.map(|(_, v)| v))
    }
}
