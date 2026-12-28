//! Vec::into_raw_parts transfers ownership. Its length and capacity
//! are ordinary wasm32 words. The pointer component remains symbolic.
use super::*;

impl Scope<'_> {
    pub(super) fn bind_raw_parts(
        &mut self,
        local: &syn::Local,
        m: &syn::ExprMethodCall,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(&(slot, _)) = path(strip(&m.receiver))
            .ok()
            .as_ref()
            .and_then(|s| self.names.get(s))
        else {
            return Ok(false);
        };
        let mut base = self.get(slot);
        if base.ty == Ty::OwnedText {
            base = base.array_view(heap::ty(&Ty::U8));
        }
        let Ty::HeapVec(t) = &base.ty else {
            return Ok(false);
        };
        count("into_raw_parts", m.args.len(), 0)?;
        let syn::Pat::Tuple(tuple) = &local.pat else {
            return Err("destructure Vec::into_raw_parts() as (pointer, length, capacity)".into());
        };
        if tuple.elems.len() != 3
            || m.turbofish.is_some()
            || local.init.as_ref().unwrap().diverge.is_some()
        {
            return Err("destructure Vec::into_raw_parts() as (pointer, length, capacity)".into());
        }
        self.consume_allocation(slot)?;
        let mut names = BTreeSet::new();
        for (i, pat) in tuple.elems.iter().enumerate() {
            if matches!(pat, syn::Pat::Wild(_)) {
                continue;
            }
            let syn::Pat::Ident(id) = pat else {
                return Err("bind a raw part to a local name".into());
            };
            if id.by_ref.is_some() || id.subpat.is_some() || !names.insert(id.ident.to_string()) {
                return Err("use three distinct local names for raw parts".into());
            }
            if i == 0 {
                if id.mutability.is_some() {
                    return Err("use an immutable name for a relative pointer".into());
                }
                let p = Pointer {
                    root: slot,
                    generation: self.allocation_generation(slot),
                    start: num(0),
                    span: None,
                    stride: stride(t)?,
                    pointee: (**t).clone(),
                    mutable: true,
                    wrapped: false,
                };
                self.bind_pointer_name(&id.ident, p)?;
            } else {
                let value = if i == 1 {
                    arrays::len(&base)
                } else {
                    self.capacity_of(slot)?
                };
                self.bind_value(pat, value, code)?;
            }
        }
        Ok(true)
    }
}
