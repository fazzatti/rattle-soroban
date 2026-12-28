//! A PeekMut names the original maximum even if its value has been
//! lowered. Popping a modified guard removes that same element, so start
//! the hole repair from the pre-borrow layout, not the repriced heap.
use super::*;

#[derive(Clone)]
pub(in crate::soroban::frontend) struct Guard {
    pub repair: Code,
    pub original: Expr,
    pub depth: usize,
    pub taken: bool,
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn pop_priority_guard(
        &mut self,
        c: &syn::ExprCall,
    ) -> Res<Expr> {
        const EXPECT: &str = "PeekMut::pop needs an active BinaryHeap guard";
        count("PeekMut::pop", c.args.len(), 1)?;
        let arg = &c.args[0];
        let (place, root) = if let Ok(name) = path(borrows::strip(arg)) {
            let &(slot, _) = self.names.get(&name).ok_or(EXPECT)?;
            self.available(slot)?;
            (
                self.aliases.get(&slot).ok_or(EXPECT)?.clone(),
                self.get(slot),
            )
        } else {
            self.access(arg)?.ok_or(EXPECT)?
        };
        let current = place.priority_item().ok_or(EXPECT)?;
        let guard = self.heap_repairs.get_mut(&current).unwrap();
        if self.spec || guard.depth != self.control.len() {
            return Err("consume PeekMut in its original loop or callback".into());
        }
        guard.taken = true;
        let original = guard.original.clone();
        let mut code = vec![];
        let result = self.save(root, &mut code);
        let n = self.save(len(&original), &mut code);
        assign(&mut code, place.slot, original);
        self.pop_root(place.slot, n, &mut code)?;
        self.write_back(place.slot, &mut code);
        Ok(append(code, result))
    }
}
