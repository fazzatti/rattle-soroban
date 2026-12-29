//! A captured collection has a half-open interval of unconsumed items.
//! Both directions use the same projection and callback state. A clone
//! snapshots the private Wasm locals without replaying any initializer.
use super::*;

pub(in super::super) struct Window {
    base: u32,
    first: u32,
    end: u32,
    reversed: bool,
}

pub(super) struct Frame {
    pub(super) back: Expr,
    base: u32,
    slots: u32,
    initialized: BTreeSet<u32>,
}

impl Pipeline<'_> {
    // These adapters consume exactly one element in either direction.
    // Stateful adaptors such as skip, take, zip and peekable retain their
    // existing forward pull. Mutable items must never be duplicated.
    pub(in super::super) fn indexed(&self, ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::Array(..) | Ty::Slice(..) | Ty::Bytes | Ty::BytesN(_) | Ty::Map(..) | Ty::Vec(_)
        ) && self.adapters.iter().all(|m| {
            matches!(
                m.method.to_string().as_str(),
                "rev" | "fuse" | "copied" | "cloned" | "map" | "inspect" | "unwrapped"
            )
        })
    }
}

// Get/Set are the only instructions carrying a Wasm local index.
fn visit(code: &mut Code, f: &mut impl FnMut(&mut u32, bool)) {
    for step in code {
        match step {
            Step::Get(i) => f(i, false),
            Step::Set(i) => f(i, true),
            Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                visit(a, f);
                visit(b, f);
            }
            Step::Block(body) | Step::Old(body) => visit(body, f),
            _ => {}
        }
    }
}

impl Window {
    pub(in super::super) fn new(base: u32, first: u32, end: u32, reversed: bool) -> Self {
        Self {
            base,
            first,
            end,
            reversed,
        }
    }

    pub(super) fn capture(
        self,
        scope: &mut Scope<'_>,
        mut walk: Traversal,
        code: &mut Code,
    ) -> Cursor {
        let mut initialized = walk
            .init
            .iter()
            .filter_map(|step| match step {
                Step::Set(i) if *i >= self.base => Some(*i),
                _ => None,
            })
            .collect::<BTreeSet<_>>();
        code.append(&mut walk.init);
        let slot = scope.locals.len() as u32;
        let value = scope.save(walk.item.unwrap(), &mut walk.body);
        let remaining = Local::new(scope, scope.get(self.end), code);
        initialized.insert(remaining.index);
        let produce = |body| {
            select(
                walk.test.clone(),
                pattern::append(body, flag(true)),
                flag(false),
            )
        };
        // The input index is private and cannot be bound by the callback.
        // Pull the last item by reading --end in its place. Do this only
        // after the common bounds check, even when the collection is empty.
        let mut reverse = walk.body.clone();
        visit(&mut reverse, &mut |i, write| {
            if *i == self.first {
                debug_assert!(!write);
                *i = self.end;
            }
        });
        let mut backwards = Local {
            index: self.end,
            ty: Ty::U32,
        }
        .change("-");
        backwards.extend(reverse);
        walk.body.append(&mut walk.advance);
        let mut ready = produce(walk.body);
        let mut back = produce(backwards);
        if self.reversed {
            std::mem::swap(&mut ready, &mut back);
        }
        let frame = Frame {
            back,
            base: self.base,
            slots: scope.locals.len() as u32 - self.base,
            initialized,
        };
        Cursor {
            pull: Pull {
                slot,
                ready,
                value,
                depth: walk.depth,
            },
            buffered: None,
            remaining: Some(remaining),
            limit: walk.limit,
            indexed: Some(frame),
        }
    }
}

impl Scope<'_> {
    pub(in super::super) fn cloned_cursor(&self, e: &E) -> Option<Rc<Cursor>> {
        let E::MethodCall(m) = strip_parens(e) else {
            return None;
        };
        if m.method != "clone" || m.turbofish.is_some() || !m.args.is_empty() {
            return None;
        }
        named(self, strip_parens(&m.receiver))
    }
}

impl Cursor {
    pub(in super::super) fn duplicate(&self, scope: &mut Scope<'_>, code: &mut Code) -> Res<Self> {
        self.available(scope)?;
        let frame = self
            .indexed
            .as_ref()
            .ok_or("clone requires an indexed collection iterator without stateful adapters")?;
        let base = scope.locals.len() as u32;
        let offset = base - frame.base;
        let mut ready = self.pull.ready.clone();
        let mut back = frame.back.clone();
        let mut captured = false;
        let mut relocate = |i: &mut u32, write| {
            if *i >= frame.base {
                *i += offset;
            } else if write {
                captured = true;
            }
        };
        visit(&mut ready.code, &mut relocate);
        visit(&mut back.code, &mut relocate);
        if captured {
            return Err("cannot clone an iterator that mutates a borrowed capture".into());
        }
        // Reserve fresh scratch slots but copy only the initialized source,
        // interval bounds, length and move captures. The result is undefined
        // before the first pull and must never be read by clone.
        let end = frame.base + frame.slots;
        scope
            .locals
            .extend_from_within(frame.base as usize..end as usize);
        let initialized = frame
            .initialized
            .iter()
            .map(|&i| {
                code.extend([Step::Get(i), Step::Set(i + offset)]);
                i + offset
            })
            .collect();
        let slot = self.pull.slot + offset;
        // Indexed sources produce whole items. Zip and enumerate carry
        // per-component reference depths and stay on the forward path.
        debug_assert!(scope.pair_depths(&self.pull.value).is_none());
        let pull = Pull {
            slot,
            ready,
            value: scope.get(slot),
            depth: self.pull.depth,
        };
        let remaining = Local {
            index: self.remaining.as_ref().unwrap().index + offset,
            ty: Ty::U32,
        };
        Ok(Self {
            pull,
            buffered: None,
            remaining: Some(remaining),
            limit: self.limit,
            indexed: Some(Frame {
                back,
                base,
                slots: frame.slots,
                initialized,
            }),
        })
    }
}
