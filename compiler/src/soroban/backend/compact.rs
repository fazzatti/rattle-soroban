//! Reduce function overhead after every helper and import is known.
//! Keep a separate ordered site list for replay. Two distinct typed
//! operations can have the same representation, even at the same PC.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Binding {
    Call(u32),
    Constant(i64),
    Identity,
    Inline(usize),
}

#[derive(Clone, Copy)]
enum Route {
    Final(Binding),
    Via(u32),
}

fn resolve(routes: &[Route], mut id: usize) -> Res<Binding> {
    // Real recursion has at least a guard, and remains a function. A
    // cycle consisting entirely of unconditional forwards is an error.
    for _ in routes {
        match routes[id] {
            Route::Final(binding) => return Ok(binding),
            Route::Via(next) => id = next as usize,
        }
    }
    Err("cycle in forwarding adapters".into())
}

impl Adapter {
    fn shortcut(&self, argc: usize, uses: usize) -> Option<Route> {
        if self.locals != 0 || !self.dynamic.is_empty() {
            return None;
        }
        match self.ops.as_slice() {
            // A constant and its call are both one instruction. The
            // shortest constants are no larger than a call. Keep wide
            // repeated words out of line to bound code growth.
            [I::I64Const(n)] if argc == 0 && (uses <= 3 || (-64..64).contains(n)) => {
                Some(Route::Final(Binding::Constant(*n)))
            }
            [I::LocalGet(0)] if argc == 1 => Some(Route::Final(Binding::Identity)),
            [gets @ .., I::Call(id)]
                if gets.len() == argc
                    && gets
                        .iter()
                        .enumerate()
                        .all(|(i, op)| matches!(op, I::LocalGet(local) if *local == i as u32)) =>
            {
                // Only internal calls have relocation records. Import 0
                // and helper 0 can have identical provisional operands.
                Some(if self.checks.is_empty() {
                    Route::Final(Binding::Call(*id))
                } else {
                    Route::Via(*id)
                })
            }
            _ => None,
        }
    }
}

struct Projection {
    slot: u32,
    helper: usize,
    prefix: usize,
}

impl Layout {
    // A wire Option carries Void for None. A wire Result carries an Error
    // for Err. Unwrap and UnwrapError do nothing but trap on the opposite
    // sentinel and return the input word. Only the same slot, immediately
    // on the corresponding edge of this particular probe, is a proven read.
    // Never apply this to packed outcomes, where the payload is a projection.
    fn guarded_projection(
        &self,
        guard: &[Step],
        arm: &[Step],
        taken: bool,
        space: &linear::Space,
    ) -> Option<Projection> {
        // is_none(), is_err() and negative-first matches negate a Bool.
        let (guard, present) = match guard {
            [prefix @ .., Step::Call(Call {
                op: Op::Literal(value),
                args,
                ret: Ty::Bool,
            }), Step::Call(Call {
                op: Op::Arithmetic(equal),
                args: operands,
                ret: Ty::Bool,
            })] if value == "0"
                && args.is_empty()
                && equal == "=="
                && *operands == [Ty::Bool, Ty::Bool] =>
            {
                (prefix, !taken)
            }
            _ => (guard, taken),
        };
        let [.., Step::Get(slot), Step::Call(
            probe @ Call {
                op: Op::IsSome,
                args,
                ret: Ty::Bool,
            },
        )] = guard
        else {
            return None;
        };
        let (op, payload) = match (args.as_slice(), present) {
            ([Ty::Option(t) | Ty::Result(t, _)], true) => (Op::Unwrap, t),
            ([Ty::Result(_, e)], false) => (Op::UnwrapError, e),
            _ => return None,
        };
        // try_invoke_contract starts its success pair with a literal true.
        // This has no effect or slot access. Keep it in its original place.
        let prefix = usize::from(
            present
                && matches!(arm.first(),
                    Some(Step::Call(Call { op: Op::Literal(bit), args, ret: Ty::Bool }))
                        if bit == "1" && args.is_empty()
                ),
        );
        let [Step::Get(source), Step::Call(read), ..] = &arm[prefix..] else {
            return None;
        };
        if source != slot
            || read.op != op
            || read.args != *args
            || read.ret != **payload
            || !matches!(space.helper(probe), Helper::Typed(_))
            || !matches!(space.helper(read), Helper::Typed(_))
        {
            return None;
        }
        let helper = self
            .helpers
            .iter()
            .position(|h| matches!(h, Helper::Typed(c) if c == read))?;
        Some(Projection {
            slot: *slot,
            helper,
            prefix: prefix + 1,
        })
    }

    pub(super) fn accepted_reads(
        &mut self,
        guard: &[Step],
        yes: &[Step],
        no: &[Step],
        space: &linear::Space,
    ) {
        self.accepted_read(guard, yes, space);
        for (arm, taken) in [(yes, true), (no, false)] {
            if let Some(read) = self.guarded_projection(guard, arm, taken, space) {
                *self.accepted.entry(read.helper).or_default() += 1;
            }
        }
    }

    // An unchecked occurrence keeps the trapping adapter. In that case
    // elide only this occurrence and replay it as a zero-byte typed site.
    pub(super) fn guarded_site(
        &self,
        guard: &[Step],
        arm: &[Step],
        taken: bool,
        space: &linear::Space,
    ) -> Option<(usize, Action)> {
        let Projection {
            slot,
            helper,
            prefix,
        } = self.guarded_projection(guard, arm, taken, space)?;
        (self.bindings[helper] != Binding::Identity)
            .then_some((prefix, Action::Guarded { slot, helper }))
    }

    // A successful probe leaves the checked word unchanged. There must
    // be no intervening write, call or alternative source for the read.
    // The allowed types either check a tag or additionally ask for the
    // length of an immutable byte object. Keep aggregate and wrapper
    // conversions with their potentially observable host operations.
    pub(super) fn accepted_read(&mut self, guard: &[Step], yes: &[Step], space: &linear::Space) {
        let [.., Step::Get(src), Step::Call(
            probe @ Call {
                op: Op::Accepts(ty),
                args,
                ret: Ty::Bool,
            },
        )] = guard
        else {
            return;
        };
        let [Step::Get(id), Step::Call(convert), ..] = yes else {
            return;
        };
        if id != src
            || *args != [Ty::Val]
            || convert.args != *args
            || &convert.ret != ty
            || convert.op != Op::Convert
            || !matches!(space.helper(probe), Helper::Typed(_))
        {
            return;
        }
        let inner = if let Ty::Option(t) = ty {
            t.as_ref()
        } else {
            ty
        };
        if !matches!(
            inner,
            Ty::Bool
                | Ty::U32
                | Ty::I32
                | Ty::I64
                | Ty::U64
                | Ty::I128
                | Ty::U128
                | Ty::Bytes
                | Ty::BytesN(_)
                | Ty::String
                | Ty::Symbol
                | Ty::Address
                | Ty::Error
        ) {
            return;
        }
        let actual = space.helper(convert);
        if let Some(index) = self.helpers.iter().position(|h| *h == actual) {
            *self.accepted.entry(index).or_default() += 1;
        }
    }

    pub(super) fn compact(&mut self, adapters: &[Adapter], dynamic: usize) -> Res<w::CodeSection> {
        // Different narrow types and their widened forms may encode
        // the very same word. Reuse a constant body we already retain,
        // without adding a new function for several infrequent aliases.
        // Body coalescing keeps the typed replay sites distinct.
        let mut shared = BTreeSet::new();
        for (i, adapter) in adapters.iter().enumerate() {
            if let [I::I64Const(n)] = adapter.ops.as_slice() {
                if self.helpers[i].argc() == 0 && adapter.shortcut(0, self.uses[i]).is_none() {
                    shared.insert(*n);
                }
            }
        }
        let mut routes = Vec::with_capacity(adapters.len());
        for (i, (adapter, helper)) in adapters.iter().zip(&self.helpers).enumerate() {
            let direct = match helper {
                // A single unchecked or indirect use keeps the trapping
                // adapter available. Replay retains each typed operation.
                Helper::Typed(c) if self.uses[i] == 0 && self.sentinels.contains_key(c) => {
                    Some(Route::Final(Binding::Identity))
                }
                Helper::Typed(_) if self.accepted.get(&i) == Some(&self.uses[i]) => {
                    Some(Route::Final(Binding::Identity))
                }
                Helper::ArrayInput | Helper::Page => None,
                Helper::Buffer(c) if linear::allocates(c) => None,
                _ if matches!(adapter.ops.as_slice(), [I::I64Const(n)] if shared.contains(n)) => {
                    None
                }
                _ => adapter.shortcut(helper.argc(), self.uses[i]),
            };
            routes.push(direct.unwrap_or_else(|| {
                let id = self.imports + self.retained.len() as u32;
                self.retained.push(i);
                Route::Final(Binding::Call(id))
            }));
        }
        self.bindings = (0..routes.len())
            .map(|i| resolve(&routes, i))
            .collect::<Res<_>>()?;

        // A redirect can make two callers identical. Re-encode until a
        // pass deletes no bodies. Each pass retains the first occurrence
        // and strictly decreases the number of bodies or terminates.
        loop {
            let mut code = w::CodeSection::new();
            let mut unique = BTreeMap::new();
            let mut keep = Vec::new();
            let mut remap = Vec::with_capacity(self.retained.len());
            for &i in &self.retained {
                let body = adapters[i].finish(self, dynamic);
                let key = (self.helpers[i].argc(), body.clone().into_raw_body());
                let index = unique.entry(key).or_insert_with(|| {
                    let index = self.imports + keep.len() as u32;
                    keep.push(i);
                    code.function(&body);
                    index
                });
                remap.push(*index);
            }
            if keep.len() == self.retained.len() {
                if self.inline(adapters) {
                    continue;
                }
                let placed = self.place_literals(adapters);
                // Share validators before frames are placed. The last
                // pass relocates both kinds of inline call together.
                let shared = self.share_host_checks(adapters);
                let framed = self.inline_frames(adapters);
                if shared || placed || framed {
                    code = w::CodeSection::new();
                    for &i in &self.retained {
                        code.function(&adapters[i].finish(self, dynamic));
                    }
                }
                return Ok(code);
            }
            self.retained = keep;
            for binding in &mut self.bindings {
                if let Binding::Call(target) = binding {
                    if let Some(i) = target.checked_sub(self.imports) {
                        *target = remap[i as usize];
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/compact.rs"]
mod tests;
