//! Erase transient reference views after binding callback parameters.
//! A mutable item always retains its owning local for write-through.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum View {
    Owned,
    Shared,
    Exclusive(u32),
    Item(u32, u32),
    Tree(u32, u32),
    MapEntry(u32, u32),
    MapEdge(u32, u32),
    Priority(u32, u32),
    Buffered(u32),
    Window(u32, u32, u32),
    Rows(u32, u32, u32),
    Split([slices::pieces::Location; 2]),
    Disjoint(slices::disjoint::Parts),
}

impl View {
    pub(super) fn depth(self) -> usize {
        usize::from(!matches!(self, Self::Owned))
    }

    pub(super) fn place(self, error: bool) -> Option<borrows::Place> {
        match self {
            Self::Exclusive(slot) => Some(if error {
                borrows::Place::failure(slot)
            } else {
                borrows::Place::success(slot)
            }),
            Self::Tree(slot, key) => Some(borrows::Place::tree(slot, key)),
            Self::Buffered(slot) => Some(borrows::Place::whole(slot)),
            Self::Priority(slot, current) => Some(borrows::Place::priority(slot, current)),
            Self::Item(slot, key) => Some(borrows::Place::element(
                slot,
                Expr::one(Ty::U32, Step::Get(key)),
            )),
            Self::Rows(slot, start, end) => Some(borrows::Place::rows(slot, start, end)),
            Self::Window(slot, start, end) if !error => {
                Some(borrows::Place::window(slot, start, end))
            }
            _ => None,
        }
    }

    pub(super) fn apply(
        self,
        scope: &mut Scope<'_>,
        f: &E,
        values: Vec<Expr>,
        error: bool,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        if let (Self::Disjoint(parts), [input]) = (self, values.as_slice()) {
            if error {
                return scope.callback(f, values, false, hint);
            }
            return scope.disjoint_callback(parts, f, input.clone(), hint);
        }
        if let (Self::Split(locations), [input]) = (self, values.as_slice()) {
            return scope.split_callback(locations, f, input.clone(), hint);
        }
        if let (Some(place), [input]) = (self.place(error), values.as_slice()) {
            scope.mutable_callback(f, input.clone(), place, hint)
        } else {
            scope.callback_with_setup(f, values, &[self.depth()], hint, None)
        }
    }
}

fn call(e: &E) -> Option<&syn::ExprMethodCall> {
    match e {
        E::MethodCall(m) if m.turbofish.is_none() && m.args.is_empty() => Some(m),
        E::Paren(p) => call(&p.expr),
        _ => None,
    }
}

// Pin::new is only accepted on references to concrete, movable locals.
// No raw pointer, projection through unsafe code or pinning API is emitted.
pub(super) fn view(e: &E) -> Res<Option<(&E, bool)>> {
    let Some(v) = call(e) else { return Ok(None) };
    let base = v.receiver.as_ref();
    match v.method.to_string().as_str() {
        "as_mut" | "as_ref" => Ok(Some((base, v.method == "as_mut"))),
        "as_deref" | "as_deref_mut" => {
            let mutable = v.method == "as_deref_mut";
            if let Some(inner) = call(base) {
                if inner.method == if mutable { "as_mut" } else { "as_ref" } {
                    return Ok(Some((&inner.receiver, mutable)));
                }
            }
            Err("use as_deref on a shared view or as_deref_mut on a mutable view".into())
        }
        "as_pin_ref" | "as_pin_mut" => {
            let mutable = v.method == "as_pin_mut";
            if let E::Call(pin) = base {
                if matches!(
                    path(&pin.func).as_deref(),
                    Ok("Pin::new" | "core::pin::Pin::new" | "std::pin::Pin::new")
                ) {
                    if let [E::Reference(input)] = pin.args.iter().collect::<Vec<_>>().as_slice() {
                        if input.mutability.is_some() == mutable {
                            return Ok(Some((&input.expr, mutable)));
                        }
                    }
                }
            }
            Err("use Pin::new with a matching reference to the local Option".into())
        }
        _ => Ok(None),
    }
}

pub(super) fn elements(e: &E) -> Option<(&E, bool)> {
    let m = call(e)?;
    matches!(m.method.to_string().as_str(), "each_ref" | "each_mut")
        .then_some((&m.receiver, m.method == "each_mut"))
}

pub(super) fn slice(e: &E) -> Option<(&E, bool)> {
    let m = call(e)?;
    matches!(m.method.to_string().as_str(), "as_slice" | "as_mut_slice")
        .then_some((&m.receiver, m.method == "as_mut_slice"))
}

impl Scope<'_> {
    pub(super) fn shared_collection_item(&self, expr: &E) -> bool {
        if self.shared_tree_item(expr) {
            return true;
        }
        let E::MethodCall(m) = borrows::strip(expr) else {
            return false;
        };
        if m.method == "peek" && self.priority_slot(&m.receiver).is_some() {
            return true;
        }
        matches!(m.method.to_string().as_str(), "front" | "back" | "get")
            && path(borrows::strip(&m.receiver))
                .ok()
                .and_then(|name| self.names.get(&name))
                .is_some_and(|&(slot, _)| {
                    matches!(
                        self.locals[slot as usize],
                        Ty::HeapDeque(_) | Ty::HeapList(_)
                    )
                })
    }

    pub(super) fn viewing_method(
        &mut self,
        m: &syn::ExprMethodCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        if m.turbofish.is_some() {
            return Ok(None);
        }
        let receiver = &m.receiver;
        let name = m.method.to_string();
        let id = name.as_str();
        let args = m.args.iter().collect::<Vec<_>>();
        if let Some((root, mutable)) = elements(receiver) {
            let value = self.expr(root, None)?;
            let (_, n) = value
                .ty
                .array()
                .ok_or("each_ref and each_mut need a fixed array")?;
            let mode = if mutable {
                if self.spec {
                    return Err("mutable views belong in the contract body".into());
                }
                View::Exclusive(self.writable(root)?)
            } else {
                View::Shared
            };
            let mut code = vec![];
            let base = self.save(value, &mut code);
            let output = match (id, args.as_slice()) {
                ("map", [f]) => self.array_generate(Some((base, mode)), n, f, hint)?,
                ("len" | "is_empty", []) => self.array_method(base, id, args, hint)?,
                _ => {
                    return Err(
                        "consume array references with map, destructuring or iteration".into(),
                    )
                }
            };
            return Ok(Some(pattern::append(code, output)));
        }
        let pieces = match self.guard_method(receiver, id)? {
            Some(guard) => Some(guard),
            None => self.mutable_item(receiver)?,
        };
        let pieces = match pieces {
            Some(p) => Some(p),
            None if self.shared_collection_item(receiver) => {
                Some((self.expr(receiver, None)?, View::Shared))
            }
            None => self.split_views(receiver)?,
        };
        if let Some((value, mode)) = pieces {
            if let Some(out) = self.combinator(&value, id, &args, hint, mode)? {
                return Ok(Some(out));
            }
            return self.method(value, id, args, hint).map(Some);
        }
        if matches!(borrows::strip(receiver), E::MethodCall(m) if self.box_view(m).is_some()) {
            return Ok(None);
        }
        if let Some((root, mutable)) = view(receiver)? {
            if mutable && self.spec {
                return Err("mutable views belong in the contract body".into());
            }
            let mode = if mutable {
                View::Exclusive(self.writable(root)?)
            } else {
                View::Shared
            };
            let value = self.expr(root, None)?;
            if outcomes::parts(&value.ty).is_some() {
                if let Some(result) = self.combinator(&value, id, &args, hint, mode)? {
                    return Ok(Some(result));
                }
                return self.method(value, id, args, hint).map(Some);
            }
            if mutable {
                return Err("as_mut needs an Option or Result".into());
            }
        }
        if let Some((root, mutable)) = slice(receiver) {
            if mutable {
                self.writable(root)?;
            }
            let value = self.expr(root, None)?;
            if matches!(value.ty, Ty::Option(_) | Ty::LocalOption(_)) {
                let mut code = vec![];
                let item = self.save(value, &mut code);
                let some = outcomes::present(&item);
                let out = match (id, args.as_slice()) {
                    ("len", []) => expr::boolean_integer(some, Ty::U32)?,
                    ("is_empty", []) => self.arithmetic("==", some, Expr::literal(Ty::Bool, 0))?,
                    ("first" | "last", []) => item,
                    ("get", [pos]) => {
                        let pos = self.expr(pos, Some(&Ty::U32))?;
                        let zero = self.arithmetic("==", pos, Expr::literal(Ty::U32, 0))?;
                        let none = outcomes::absent(None, &item.ty);
                        expr::select(zero, item, none)
                    }
                    _ => return Err(format!("unsupported operation {id} on an option slice")),
                };
                return Ok(Some(pattern::append(code, out)));
            }
        }
        Ok(None)
    }
}
