//! Logical Rust Vec capacity is separate from the representation of
//! its initialized prefix. Mirror alloc::raw_vec on wasm32 without
//! reserving guest memory or materializing uninitialized elements.
use super::*;
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;

#[derive(Clone)]
pub(in crate::soroban::frontend) struct Tracking {
    enabled: bool,
    // A named owner has one u32 capacity local, shared by exclusive
    // reborrows. Copying an owned value snapshots its capacity.
    slots: BTreeMap<u32, u32>,
    // A deque's physical head moves with its allocation, including
    // across a swap, a move closure or an exclusive reborrow.
    heads: BTreeMap<u32, u32>,
    pub(super) spares: BTreeMap<u32, u32>,
    pub(super) ownership: ownership::Ownership,
}

// Ordinary vector code needs no allocation metadata. Inspect macro
// arguments too, e.g. assert_eq!(buf.capacity(), n).
fn observes(tokens: TokenStream) -> bool {
    tokens.into_iter().any(|t| match t {
        TokenTree::Group(g) => observes(g.stream()),
        TokenTree::Ident(id) => matches!(
            id.to_string().as_str(),
            "capacity"
                | "VecDeque"
                | "with_capacity"
                | "reserve"
                | "reserve_exact"
                | "try_reserve"
                | "try_reserve_exact"
                | "shrink_to"
                | "shrink_to_fit"
                | "spare_capacity_mut"
                | "into_raw_parts"
        ),
        _ => false,
    })
}

impl Tracking {
    pub(in crate::soroban::frontend) fn new(block: &syn::Block) -> Self {
        Self {
            enabled: observes(block.to_token_stream()),
            slots: BTreeMap::new(),
            heads: BTreeMap::new(),
            spares: BTreeMap::new(),
            ownership: ownership::Ownership::default(),
        }
    }
}

fn allocation_element(t: &Ty) -> Option<&Ty> {
    match t {
        Ty::HeapVec(t) | Ty::HeapDeque(t) | Ty::BinaryHeap(t) => Some(t),
        Ty::OwnedText => Some(&Ty::U8),
        _ => None,
    }
}

fn allocation_length(data: &Expr) -> Expr {
    if data.ty == Ty::OwnedText {
        len(&data.clone().array_view(ty(&Ty::U8)))
    } else {
        len(data)
    }
}

pub(in crate::soroban::frontend) struct Origin {
    cap: Expr,
    head: Option<Expr>,
}

struct Layout {
    max: u32,
    min: u32,
}

impl Layout {
    fn of(t: &Ty) -> Res<Self> {
        let size = position::stride(t)
            .map_err(|_| "Vec capacity requires a known wasm32 element layout")?;
        if size > i32::MAX as u32 {
            return Err("Vec element exceeds the wasm32 layout limit".into());
        }
        let max = (i32::MAX as u32).checked_div(size).unwrap_or(u32::MAX);
        let min = match size {
            0 => 0,
            1 => 8,
            2..=1024 => 4,
            _ => 1,
        };
        Ok(Self { max, min })
    }

    fn initial(&self, len: Expr) -> Expr {
        if self.min == 0 {
            num(u32::MAX)
        } else {
            len
        }
    }

    fn grown(&self, old: Expr, required: Expr, exact: bool) -> Expr {
        if self.min == 0 {
            return old;
        }
        if exact {
            return calc("max", old, required);
        }
        // For non-ZSTs, old <= isize::MAX. Doubling therefore always
        // fits usize; the element layout can still reject the result.
        let next = calc(
            "max",
            calc("max", calc("*", old.clone(), num(2)), required.clone()),
            num(self.min),
        );
        select(compare(">", required, old.clone()), next, old)
    }
}

impl Scope<'_> {
    fn cap_slot(&self, mut slot: u32) -> Option<u32> {
        while let Some(place) = self.aliases.get(&slot) {
            if self.locals[slot as usize] != self.locals[place.slot as usize] {
                return None;
            }
            slot = place.slot;
        }
        self.capacities.slots.get(&slot).copied()
    }

    pub(in crate::soroban::frontend) fn capacity_of(&self, slot: u32) -> Res<Expr> {
        self.cap_slot(slot).map(|id| self.get(id)).ok_or_else(|| {
            "Vec capacity requires a known wasm32 layout and a local owner with tracked allocation history".into()
        })
    }

    // A failed Vec -> Box<[T; N]> conversion returns the original Vec.
    // Carry its allocation through saved Results and the Err projection
    // only. The successful Box no longer owns the Vec's spare capacity.
    pub(in crate::soroban::frontend) fn failed_box_capacity(&self, value: &Expr) -> Option<Origin> {
        if !self.capacities.enabled {
            return None;
        }
        let src = match (&value.ty, value.code.as_slice()) {
            (Ty::LocalResult(..), [.., Step::Get(s)]) => *s,
            (Ty::HeapVec(_), [.., Step::Get(s), Step::Call(c)]) if matches!(&c.op, Op::Field(field) if field == "1") => {
                *s
            }
            _ => return None,
        };
        if !matches!(&self.locals[src as usize], Ty::LocalResult(ok, err)
            if matches!(&**ok, Ty::Boxed(t) if t.array().is_some())
                && matches!(&**err, Ty::HeapVec(_)))
        {
            return None;
        }
        Some(Origin {
            cap: self.capacity_of(src).ok()?,
            head: None,
        })
    }

    pub(in crate::soroban::frontend) fn with_capacity(&mut self, t: &Ty, n: &E) -> Res<Expr> {
        let layout = Layout::of(t)?;
        let mut code = vec![];
        let count = self.expr(n, Some(&Ty::U32))?;
        let cap = self.save_position(count, &mut code);
        if layout.min == 0 {
            assign(&mut code, cap, num(u32::MAX));
        } else {
            require(&mut code, compare("<=", self.get(cap), num(layout.max)));
        }
        let data = self.save_position(empty(t), &mut code);
        self.capacities.slots.insert(data, cap);
        Ok(append(code, self.get(data)))
    }

    // TrustedLen collection reserves the output length exactly. Rust
    // specializes direct collection from Vec and deque IntoIter, while
    // deque Drain and Vec Splice have exact hints but lack TrustedLen.
    fn collected_capacity(&self, mut input: &E, layout: &Layout, data: Expr) -> Option<Expr> {
        let n = len(&data);
        let mut direct = true;
        loop {
            let m = match borrows::strip(input) {
                E::Range(_) => break,
                E::MethodCall(m) => m,
                _ => return None,
            };
            let receiver = borrows::strip(&m.receiver);
            match m.method.to_string().as_str() {
                "range" | "range_mut" if self.deque_slot(receiver).is_some() => break,
                "keys" | "values" | "values_mut" | "into_keys" | "into_values"
                    if self.tree_slot(receiver).is_some() =>
                {
                    break
                }
                "iter" | "iter_mut" | "into_iter" | "drain" | "splice" => {
                    if matches!(receiver, E::Array(_) | E::Repeat(_)) {
                        break;
                    }
                    let &(slot, _) = self.names.get(&path(receiver).ok()?)?;
                    let ty = &self.locals[slot as usize];
                    if m.method == "into_iter" && self.reference_depth(receiver) == 0 {
                        match ty {
                            // An adapter on Vec::IntoIter may collect in place.
                            // Refuse to guess the resulting allocation layout.
                            Ty::HeapVec(_) if !direct => return None,
                            Ty::HeapVec(_) => return self.capacity_of(slot).ok(),
                            Ty::HeapDeque(_) if direct && matches!(data.ty, Ty::HeapDeque(_)) => {
                                return self.capacity_of(slot).ok()
                            }
                            _ => {}
                        }
                    }
                    if matches!(ty, Ty::HeapList(_) | Ty::BinaryHeap(_))
                        || (m.method == "splice" && matches!(ty, Ty::HeapVec(_)))
                        || (m.method == "drain" && matches!(ty, Ty::HeapDeque(_)))
                    {
                        let first = calc("max", n.clone(), num(layout.min));
                        return Some(layout.initial(select(
                            compare("==", n, num(0)),
                            num(0),
                            first,
                        )));
                    }
                    if ty.sequence_storage().is_none()
                        && !matches!(ty, Ty::HeapMap(..) | Ty::HeapSet(_))
                    {
                        return None;
                    }
                    break;
                }
                "map" | "rev" | "copied" | "cloned" | "enumerate" | "take" => {
                    input = receiver;
                    direct = false;
                }
                _ => return None,
            }
        }
        Some(layout.initial(n))
    }

    // Capture the origin before the binding shadows a possible source.
    // Exact allocations are computed from the saved value, never by
    // re-evaluating an element, a split, or a constructor argument.
    pub(in crate::soroban::frontend) fn capacity_origin(
        &self,
        e: &E,
        value: &Expr,
        dst: u32,
    ) -> Option<Origin> {
        if !self.capacities.enabled && !matches!(value.ty, Ty::HeapDeque(_)) {
            return None;
        }
        let layout = Layout::of(allocation_element(&value.ty)?).ok()?;
        let mut input = borrows::strip(e);
        let mut deque = matches!(value.ty, Ty::HeapDeque(_));
        // Vec and VecDeque transfer their allocation through nested From
        // calls. Any intermediate conversion to Vec removes the ring gap.
        while let E::Call(c) = input {
            let E::Path(p) = &*c.func else { break };
            if p.path.segments.len() != 4
                || p.path.segments[3].ident != "from"
                || !(types::alloc_vec(&p.path)
                    || types::alloc_deque(&p.path)
                    || types::alloc_heap(&p.path))
            {
                break;
            }
            deque &= types::alloc_deque(&p.path);
            input = borrows::strip(c.args.first()?);
        }
        let cap = self.initial_capacity(input, value, dst, &layout)?;
        let head = if deque {
            match cap.code.as_slice() {
                [Step::Get(id)] => self.capacities.heads.get(id).map(|&h| self.get(h)),
                _ => None,
            }
        } else {
            None
        };
        Some(Origin { cap, head })
    }

    fn initial_capacity(&self, input: &E, value: &Expr, dst: u32, layout: &Layout) -> Option<Expr> {
        let exact = match input {
            E::Array(_) | E::Repeat(_) | E::Reference(_) => true,
            E::Path(_) => {
                if let Some(&(slot, _)) = path(input)
                    .ok()
                    .as_ref()
                    .and_then(|name| self.names.get(name))
                    .filter(|&&(slot, _)| allocation_element(&self.locals[slot as usize]).is_some())
                {
                    return self.capacity_of(slot).ok();
                }
                true
            }
            E::Call(c)
                if value.ty == Ty::OwnedText
                    && path(&c.func).as_deref() == Ok("alloc::string::String::from") =>
            {
                let source = borrows::strip(c.args.first()?);
                if self.reference_depth(source) == 0 {
                    if let Some(&(slot, _)) =
                        path(source).ok().as_ref().and_then(|s| self.names.get(s))
                    {
                        if self.locals[slot as usize] == Ty::OwnedText {
                            return self.capacity_of(slot).ok();
                        }
                    }
                    if matches!(source,E::Call(inner) if matches!(&*inner.func,E::Path(p) if types::alloc_string(&p.path)))
                    {
                        return self.initial_capacity(source, value, dst, layout);
                    }
                }
                true
            }
            E::Call(c) => matches!(&*c.func, E::Path(p)
                if (types::alloc_vec(&p.path) || types::alloc_string(&p.path) || types::alloc_deque(&p.path) || types::alloc_heap(&p.path)) && p.path.segments.len() == 4
                    && matches!(p.path.segments[3].ident.to_string().as_str(), "new" | "default" | "from")),
            E::Macro(m) => is_vec(&m.mac.path),
            E::MethodCall(m) if m.method == "into" && self.boxed_slice_input(&m.receiver) => true,
            E::MethodCall(m) if m.method == "collect" && value.ty != Ty::OwnedText => {
                let data = Expr::one(value.ty.clone(), Step::Get(dst));
                return self.collected_capacity(&m.receiver, layout, data);
            }
            E::MethodCall(m)
                if (m.method == "into_vec" || m.method == "into_sorted_vec")
                    && self.priority_input(&m.receiver) =>
            {
                return self.capacity_origin(&m.receiver, value, dst).map(|v| v.cap);
            }
            E::MethodCall(m) if m.method == "into_flattened" => {
                let &(owner, _) = self.names.get(&path(borrows::strip(&m.receiver)).ok()?)?;
                let (row, _) = self.locals[owner as usize].sequence()?;
                let (_, width) = row.array()?;
                return Some(layout.initial(calc("*", self.capacity_of(owner).ok()?, num(width))));
            }
            E::MethodCall(m)
                if value.ty == Ty::OwnedText && (m.method == "unwrap" || m.method == "expect") =>
            {
                match borrows::strip(&m.receiver) {
                    E::Call(c)
                        if path(&c.func).as_deref() == Ok("alloc::string::String::from_utf8") =>
                    {
                        let &(owner, _) = self
                            .names
                            .get(&path(borrows::strip(c.args.first()?)).ok()?)?;
                        return self.capacity_of(owner).ok();
                    }
                    _ => false,
                }
            }
            E::MethodCall(m) => matches!(
                m.method.to_string().as_str(),
                "clone"
                    | "to_vec"
                    | "join"
                    | "connect"
                    | "concat"
                    | "repeat"
                    | "to_ascii_lowercase"
                    | "to_ascii_uppercase"
                    | "split_off"
                    | "into_vec"
                    | "into_string"
                    | "to_string"
                    | "to_owned"
            ),
            _ => false,
        };
        if exact {
            let data = Expr::one(value.ty.clone(), Step::Get(dst));
            return Some(layout.initial(allocation_length(&data)));
        }
        let Some(Step::Get(src)) = value
            .code
            .iter()
            .rev()
            .find(|s| !matches!(s,Step::Call(c) if c.op==Op::Representation))
        else {
            return None;
        };
        self.capacity_of(*src).ok()
    }

    pub(in crate::soroban::frontend) fn deque_head(&self, owner: u32) -> Res<u32> {
        self.cap_slot(owner)
            .and_then(|c| self.capacities.heads.get(&c).copied())
            .ok_or_else(|| {
                "VecDeque operation needs a local owner with a known layout and ring history".into()
            })
    }

    pub(in crate::soroban::frontend) fn bind_capacity(
        &mut self,
        dst: u32,
        origin: Option<Origin>,
        code: &mut Code,
    ) {
        if let Some(Origin { cap, head }) = origin {
            let slot = self.save_position(cap, code);
            self.capacities.slots.insert(dst, slot);
            if matches!(self.locals[dst as usize], Ty::HeapDeque(_)) {
                let h = self.save_position(head.unwrap_or_else(|| num(0)), code);
                self.capacities.heads.insert(slot, h);
            }
        }
    }

    // mem::take, mem::replace and moved captures return an owner
    // independent of subsequent changes to the original binding.
    pub(in crate::soroban::frontend) fn snapshot_capacity(
        &mut self,
        src: u32,
        dst: u32,
        code: &mut Code,
    ) {
        if self.locals[src as usize] == self.locals[dst as usize] {
            if let Some(id) = self.cap_slot(src) {
                let head = self.capacities.heads.get(&id).map(|&h| self.get(h));
                self.bind_capacity(
                    dst,
                    Some(Origin {
                        cap: self.get(id),
                        head,
                    }),
                    code,
                );
            }
        }
    }

    pub(in crate::soroban::frontend) fn swap_capacity(
        &mut self,
        left: u32,
        right: u32,
        saved: u32,
        code: &mut Code,
    ) -> Res<()> {
        if self.locals[saved as usize] == self.locals[left as usize] {
            self.possible_reallocation(left);
        }
        if self.locals[saved as usize] == self.locals[right as usize] {
            self.possible_reallocation(right);
        }
        if allocation_element(&self.locals[saved as usize]).is_none() {
            return Ok(());
        }
        match (self.cap_slot(left), self.cap_slot(right)) {
            (Some(a), Some(b)) => {
                assign(code, a, self.get(b));
                assign(code, b, self.capacity_of(saved)?);
                if let Some(&h) = self.capacities.heads.get(&a) {
                    let k = self.deque_head(right)?;
                    assign(code, h, self.get(k));
                    assign(code, k, self.get(self.deque_head(saved)?));
                }
            }
            (None, None) => {}
            _ => return Err("cannot swap Vec owners with incomplete allocation history".into()),
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn take_capacity(
        &mut self,
        slot: u32,
        t: &Ty,
        code: &mut Code,
    ) -> Res<()> {
        self.possible_reallocation(slot);
        if let Some(cap) = self.cap_slot(slot) {
            assign(code, cap, Layout::of(t)?.initial(num(0)));
            if let Some(&h) = self.capacities.heads.get(&cap) {
                assign(code, h, num(0));
            }
        }
        Ok(())
    }

    pub(in crate::soroban::frontend) fn replace_capacity(
        &mut self,
        slot: u32,
        source: &E,
        value: &Expr,
    ) -> Res<Option<(u32, Expr)>> {
        if self.locals[slot as usize] == value.ty {
            self.possible_reallocation(slot);
        }
        if allocation_element(&value.ty).is_none() {
            return Ok(None);
        }
        let Some(cap) = self.cap_slot(slot) else {
            return Ok(None);
        };
        let origin = self
            .capacity_origin(source, value, slot)
            .ok_or("cannot determine the allocation history of this Vec replacement")?;
        let mut code = vec![];
        if let Some(&h) = self.capacities.heads.get(&cap) {
            assign(&mut code, h, origin.head.unwrap_or_else(|| num(0)));
        }
        Ok(Some((cap, append(code, origin.cap))))
    }

    pub(in crate::soroban::frontend) fn check_extension(&self, slot: u32, source: &E) -> Res<()> {
        if self.cap_slot(slot).is_some()
            && !matches!(
                borrows::strip(source),
                E::Array(_) | E::Repeat(_) | E::Range(_)
            )
        {
            return Err(
                "Vec capacity needs an exact-size extension from an array or integer range".into(),
            );
        }
        Ok(())
    }

    pub(super) fn capacity_observer(&mut self, m: &syn::ExprMethodCall) -> Res<Option<Expr>> {
        if m.turbofish.is_some() {
            return Ok(None);
        }
        if let Some(size) = self.spare_size(m)? {
            return Ok(Some(size));
        }
        let (owner, spare) = match (m.method.to_string().as_str(), borrows::strip(&m.receiver)) {
            ("capacity", receiver) => (receiver, false),
            ("len" | "is_empty", E::MethodCall(view))
                if view.method == "spare_capacity_mut"
                    && view.turbofish.is_none()
                    && view.args.is_empty() =>
            {
                (borrows::strip(&view.receiver), true)
            }
            _ => return Ok(None),
        };
        let Some(&(slot, _)) = path(owner).ok().as_ref().and_then(|s| self.names.get(s)) else {
            let direct = match owner {
                E::Macro(m) => is_vec(&m.mac.path),
                E::Call(c) => {
                    matches!(&*c.func,E::Path(p) if types::alloc_vec(&p.path) || types::alloc_deque(&p.path) || types::alloc_heap(&p.path) || types::alloc_string(&p.path))
                }
                E::MethodCall(c)
                    if matches!(c.method.to_string().as_str(), "clone" | "split_off") =>
                {
                    path(borrows::strip(&c.receiver))
                        .ok()
                        .and_then(|s| self.names.get(&s))
                        .is_some_and(|&(i, _)| {
                            allocation_element(&self.locals[i as usize]).is_some()
                        })
                }
                _ => false,
            };
            if !direct || spare {
                return Ok(None);
            }
            count("capacity", m.args.len(), 0)?;
            if unknown(owner) {
                return Err("give a temporary Vec a concrete element type".into());
            }
            let value = self.expr(owner, None)?;
            let result = self
                .capacity_origin(owner, &value, self.locals.len() as u32)
                .ok_or("Vec capacity requires an explicit wasm32 layout and allocation history")?;
            let mut code = vec![];
            self.save(value, &mut code);
            return Ok(Some(append(code, result.cap)));
        };
        let owner_ty = &self.locals[slot as usize];
        if allocation_element(owner_ty).is_none() || spare && !matches!(owner_ty, Ty::HeapVec(_)) {
            return Ok(None);
        }
        count(&m.method.to_string(), m.args.len(), 0)?;
        self.available(slot)?;
        let cap = self.capacity_of(slot)?;
        if !spare {
            return Ok(Some(cap));
        }
        self.writable(owner)?;
        let available = calc("-", cap, len(&self.get(slot)));
        Ok(Some(if m.method == "len" {
            available
        } else {
            compare("==", available, num(0))
        }))
    }

    pub(in crate::soroban::frontend) fn manage_capacity(
        &mut self,
        slot: u32,
        t: &Ty,
        m: &syn::ExprMethodCall,
    ) -> Res<Expr> {
        let op = m.method.to_string();
        count(&op, m.args.len(), usize::from(op != "shrink_to_fit"))?;
        let layout = Layout::of(t)?;
        let old = self.capacity_of(slot)?;
        let cap = self.cap_slot(slot).unwrap();
        let mut code = vec![];
        let extra = if let Some(arg) = m.args.first() {
            let v = self.expr(arg, Some(&Ty::U32))?;
            self.save(v, &mut code)
        } else {
            num(0)
        };
        self.possible_reallocation(slot);
        let n = self.save(allocation_length(&self.get(slot)), &mut code);
        if op.starts_with("shrink") {
            let target = layout.initial(calc("min", old, calc("max", n, extra)));
            assign(&mut code, cap, target);
            return Ok(append(code, Expr::void()));
        }
        // Reject n+extra overflow before adding. Keep both the u32
        // overflow and the isize layout failure fallible for try_*.
        let fits = self.save(
            compare("<=", extra.clone(), calc("-", num(layout.max), n.clone())),
            &mut code,
        );
        let needed = select(fits.clone(), calc("+", n, extra), old.clone());
        let needed = self.save(needed, &mut code);
        let candidate = self.save(
            layout.grown(old.clone(), needed, op.ends_with("_exact")),
            &mut code,
        );
        let valid = select(
            fits,
            compare("<=", candidate.clone(), num(layout.max)),
            Expr::literal(Ty::Bool, 0),
        );
        let out = if op.starts_with("try_") {
            let ok = self.save(valid, &mut code);
            assign(&mut code, cap, select(ok.clone(), candidate, old));
            fallible::pair(ok, Expr::void(), Ty::Void, Ty::OpaqueError)
        } else {
            require(&mut code, valid);
            assign(&mut code, cap, candidate);
            Expr::void()
        };
        Ok(append(code, out))
    }

    // RawVec reserves the requested length before extending with
    // repeat_with. A deterministic layout error precedes callback effects.
    pub(super) fn reserve_resize(
        &mut self,
        slot: u32,
        t: &Ty,
        n: Expr,
        arg: &E,
        code: &mut Code,
    ) -> Res<()> {
        if self.cap_slot(slot).is_none() {
            if let Ok(layout) = Layout::of(t) {
                if layout.min != 0 && unsigned(arg).ok().is_none_or(|bound| bound > layout.max) {
                    require(code, compare("<=", n.clone(), num(layout.max)));
                }
            }
        }
        self.grow_to_length(slot, Some(n), code)
    }

    pub(in crate::soroban::frontend) fn grow_capacity(
        &mut self,
        slot: u32,
        code: &mut Code,
    ) -> Res<()> {
        self.grow_to_length(slot, None, code)
    }

    pub(super) fn grow_to_length(
        &mut self,
        slot: u32,
        known: Option<Expr>,
        code: &mut Code,
    ) -> Res<()> {
        self.possible_reallocation(slot);
        let Some(cap) = self.cap_slot(slot) else {
            return Ok(());
        };
        let t = allocation_element(&self.locals[slot as usize]).expect("tracked allocation");
        let layout = Layout::of(t)?;
        let required = known.unwrap_or_else(|| allocation_length(&self.get(slot)));
        let required = self.save(required, code);
        let next = layout.grown(self.get(cap), required, false);
        assign(code, cap, next);
        require(code, compare("<=", self.get(cap), num(layout.max)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wasm32_capacity_layout_covers_large_rows_without_allocating_them() {
        let row = |n| Layout::of(&Ty::Array(Box::new(Ty::U8), n));
        for (size, minimum) in [
            (0, 0),
            (1, 8),
            (2, 4),
            (1024, 4),
            (1025, 1),
            (i32::MAX as u32, 1),
        ] {
            let layout = row(size).unwrap();
            assert_eq!(layout.min, minimum);
            assert_eq!(
                layout.max,
                (i32::MAX as u32).checked_div(size).unwrap_or(u32::MAX)
            );
        }
        assert!(row(1 << 31).err().unwrap().contains("layout limit"));
        let huge = Ty::Array(Box::new(Ty::U64), 1 << 30);
        assert!(Layout::of(&huge).err().unwrap().contains("known wasm32"));
    }
}
