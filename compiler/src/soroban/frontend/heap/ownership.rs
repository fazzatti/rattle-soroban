//! A Vec allocation has no observable guest address. Use the existing
//! relative pointer model for base-independent operations, with a new
//! generation at each possible reallocation. Ownership transfers consume
//! the old binding even when a host object can be reused unchanged.
use super::*;
use borrows::{strip, Place};

#[derive(Clone, Default)]
pub(super) struct Ownership {
    taken: BTreeSet<u32>,
    boxed: BTreeSet<u32>,
    generations: BTreeMap<u32, u32>,
}

// Positions inside repeated control flow are fresh at each iteration.
// Don't compare one against an outer capture on the strength of lexical
// order alone: an earlier iteration may have moved the allocation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::soroban::frontend) struct Generation(u32, usize);

fn annotation(ty: &syn::Type, leaked: bool) -> Res<&syn::Type> {
    let target = match ty {
        syn::Type::Reference(r) if leaked && r.mutability.is_some() => &*r.elem,
        syn::Type::Path(p)
            if !leaked
                && p.qself.is_none()
                && p.path.segments.len() == 3
                && p.path.segments[0].ident == "alloc"
                && p.path.segments[1].ident == "boxed"
                && p.path.segments[2].ident == "Box" =>
        {
            let PathArguments::AngleBracketed(args) = &p.path.segments[2].arguments else {
                return Err("expected Box<[T]>".into());
            };
            let Some(GenericArgument::Type(slice)) =
                args.args.first().filter(|_| args.args.len() == 1)
            else {
                return Err("expected Box<[T]>".into());
            };
            slice
        }
        _ => return Err("expected a Box<[T]> or leaked &mut [T]".into()),
    };
    let syn::Type::Slice(slice) = target else {
        return Err("expected a slice element type".into());
    };
    Ok(&slice.elem)
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn owns_boxed_slice(&self, slot: u32) -> bool {
        self.capacities.ownership.boxed.contains(&slot)
    }

    pub(in crate::soroban::frontend) fn mark_boxed_slice(&mut self, slot: u32) {
        self.capacities.ownership.boxed.insert(slot);
    }

    pub(in crate::soroban::frontend) fn vector_available(&self, slot: u32) -> Res<()> {
        if self.capacities.ownership.taken.contains(&slot) {
            return Err("this allocation has already been consumed".into());
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn allocation_generation(
        &self,
        slot: u32,
    ) -> Option<Generation> {
        if !matches!(
            self.locals[slot as usize],
            Ty::HeapVec(_) | Ty::HeapDeque(_) | Ty::BinaryHeap(_) | Ty::Text(_) | Ty::OwnedText
        ) && !self.capacities.ownership.boxed.contains(&slot)
        {
            return None;
        }
        let revision = self
            .capacities
            .ownership
            .generations
            .get(&slot)
            .copied()
            .unwrap_or(0);
        Some(Generation(revision, self.control.len()))
    }

    pub(in crate::soroban::frontend) fn possible_reallocation(&mut self, mut slot: u32) {
        while let Some(place) = self.aliases.get(&slot) {
            if self.locals[place.slot as usize] != self.locals[slot as usize] {
                return;
            }
            slot = place.slot;
        }
        if self.allocation_generation(slot).is_some() {
            *self
                .capacities
                .ownership
                .generations
                .entry(slot)
                .or_default() += 1;
        }
    }

    pub(in crate::soroban::frontend) fn consume_allocation(&mut self, slot: u32) -> Res<()> {
        self.available(slot)?;
        if self.references.contains_key(&slot) || self.aliases.contains_key(&slot) {
            return Err("cannot move an allocation out of a borrowed local".into());
        }
        self.capacities.ownership.taken.insert(slot);
        Ok(())
    }

    fn heap_source(&self, input: &E) -> bool {
        match strip(input) {
            E::Path(_) => path(strip(input))
                .ok()
                .and_then(|s| self.names.get(&s))
                .is_some_and(|&(id, _)| matches!(self.locals[id as usize], Ty::HeapVec(_))),
            E::Reference(r) => self.heap_source(&r.expr),
            E::Macro(m) => is_vec(&m.mac.path),
            E::Call(c) => matches!(&*c.func,E::Path(p) if types::alloc_vec(&p.path)),
            E::MethodCall(m) if m.method == "clone" || m.method == "split_off" => {
                self.heap_source(&m.receiver)
            }
            _ => false,
        }
    }

    fn consume_heap_slice(&mut self, m: &syn::ExprMethodCall) -> Res<Option<(Expr, Option<u32>)>> {
        let text = m.method == "into_boxed_bytes";
        if m.turbofish.is_some()
            || (!text
                && ((m.method != "leak" && m.method != "into_boxed_slice")
                    || !self.heap_source(&m.receiver)))
            || (text
                && self
                    .receiver_type(&m.receiver)
                    .is_some_and(|t| t != Ty::BoxedText))
        {
            return Ok(None);
        }
        count(&m.method.to_string(), m.args.len(), 0)?;
        if !text && unknown(&m.receiver) {
            return Err("give a consumed temporary Vec an element type".into());
        }
        if matches!(strip(&m.receiver), E::Reference(_)) {
            return Err("cannot consume a borrowed allocation".into());
        }
        let source = self.expr(&m.receiver, None)?;
        let element = match &source.ty {
            Ty::BoxedText if text => Box::new(Ty::U8),
            Ty::HeapVec(t) if !text && self.reference_depth(&m.receiver) == 0 => t.clone(),
            _ if text => return Err("into_boxed_bytes needs Box<str>".into()),
            _ => return Err("cannot move a borrowed Vec into slice storage".into()),
        };
        let target = Ty::Slice(element, u32::MAX);
        let owner = path(strip(&m.receiver))
            .ok()
            .and_then(|s| self.names.get(&s))
            .map(|v| v.0);
        if let Some(slot) = owner {
            self.consume_allocation(slot)?;
        }
        Ok(Some((source.array_view(target), owner)))
    }

    pub(in crate::soroban::frontend) fn bind_heap_slice(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        let (slice, owner, leaked) = match strip(&init.expr) {
            e if self.boxed_slice_slot(e).is_some() => {
                let slot = self.boxed_slice_slot(e).unwrap();
                self.consume_allocation(slot)?;
                (self.get(slot), Some(slot), false)
            }
            E::MethodCall(m)
                if m.method == "clone" && self.boxed_slice_slot(&m.receiver).is_some() =>
            {
                count("clone", m.args.len(), 0)?;
                (self.expr(&m.receiver, None)?, None, false)
            }
            E::MethodCall(m) => {
                let Some((slice, owner)) = self.consume_heap_slice(m)? else {
                    return Ok(false);
                };
                (slice, owner, m.method == "leak")
            }
            _ => return Ok(false),
        };
        let pat = match &local.pat {
            syn::Pat::Type(p) => {
                let expected = self.local_type(annotation(&p.ty, leaked)?)?;
                if slice.ty.sequence().unwrap().0 != &expected {
                    return Err("mismatched slice element type".into());
                }
                &*p.pat
            }
            pat => pat,
        };
        match pat {
            syn::Pat::Wild(_) if init.diverge.is_none() => {
                code.extend(slice.code);
                code.push(Step::Drop);
            }
            syn::Pat::Ident(id)
                if id.subpat.is_none() && id.by_ref.is_none() && init.diverge.is_none() =>
            {
                if leaked {
                    // A leak reuses the allocation and exposes only its
                    // initialized prefix, with no further resize operation.
                    let hidden = self.save_position(slice, code);
                    if let Some(root) = owner {
                        self.remember_position(hidden, root);
                    }
                    self.bind_borrow(&id.ident, Place::whole(hidden), self.get(hidden), code)?;
                } else {
                    // into_boxed_slice may shrink the buffer first; it has
                    // a distinct identity from any captured Vec pointer.
                    let slot = self.locals.len() as u32;
                    self.bind_value(pat, slice, code)?;
                    self.mark_boxed_slice(slot);
                    // Moving an existing Box retains its allocation.
                    if let Some(source) = owner.filter(|s| self.owns_boxed_slice(*s)) {
                        self.remember_position(slot, source);
                    }
                }
            }
            _ => return Err("bind a consumed vector slice directly to a local".into()),
        }
        Ok(true)
    }

    pub(super) fn heap_conversion(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        if m.method == "into_vec" && m.turbofish.is_none() {
            let receiver = strip(&m.receiver);
            let boxed = if let Some(&(slot, _)) =
                path(receiver).ok().as_ref().and_then(|s| self.names.get(s))
            {
                if !self.capacities.ownership.boxed.contains(&slot) {
                    return Ok(None);
                }
                self.consume_allocation(slot)?;
                self.get(slot)
            } else if let E::MethodCall(source) = receiver {
                if source.method != "into_boxed_slice" && source.method != "into_boxed_bytes" {
                    return Ok(None);
                }
                let Some((slice, _)) = self.consume_heap_slice(source)? else {
                    return Ok(None);
                };
                slice
            } else {
                return Ok(None);
            };
            count("into_vec", m.args.len(), 0)?;
            let target = ty(boxed.ty.sequence().unwrap().0);
            return Ok(Some(boxed.array_view(target)));
        }
        Ok(self.consume_heap_slice(m)?.map(|(slice, _)| slice))
    }
}
