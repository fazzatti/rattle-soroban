//! A local iterator owns a single captured traversal. Pull expressions
//! share its Wasm cursor across consumers. Peeking buffers one item,
//! without rerunning a projection or decrementing the remaining length.
use super::*;
mod indexed;
mod peek;
pub(super) use indexed::Window;
use pull::{flag, Pull};
use std::rc::Rc;

pub(in super::super) struct Cursor {
    pull: Pull,
    buffered: Option<Local>,
    remaining: Option<Local>,
    limit: Option<u32>,
    indexed: Option<indexed::Frame>,
}

pub(super) fn named(scope: &Scope<'_>, e: &E) -> Option<Rc<Cursor>> {
    if let sdk::Handle::Cursor(c) = scope.handles.get(&path(e).ok()?)? {
        Some(c.clone())
    } else {
        None
    }
}

impl Pipeline<'_> {
    pub(super) fn peekable(&self, scope: &Scope<'_>) -> bool {
        match self.adapters.last() {
            Some(m) => m.method == "peekable",
            None => named(scope, self.source).is_some_and(|c| c.buffered.is_some()),
        }
    }
}

impl Scope<'_> {
    pub(in super::super) fn bind_cursor(
        &mut self,
        pat: &syn::Pat,
        e: &E,
        annotation: Option<&Ty>,
        code: &mut Code,
    ) -> Res<bool> {
        if let Some(cursor) = self.cloned_cursor(e) {
            let key = self.iterator_name(pat, annotation)?;
            let copy = cursor.duplicate(self, code)?;
            self.set_iterator(key, copy);
            return Ok(true);
        }
        let Some(pipe) = Pipeline::parse(self, e) else {
            return Ok(false);
        };
        let direct = match pipe.direct_case(self)? {
            Some((m, v)) if v.ty == Ty::Char => {
                Some(Traversal::character(self, m, v, None, false, None)?)
            }
            Some((m, v)) => {
                let mut text = self.text_case_copy(v, m)?;
                if let Some(t) = annotation {
                    text = text.expect(t)?;
                }
                let dst = self.locals.len() as u32;
                let capacity = self.capacity_origin(e, &text, dst);
                self.bind_shared(pat, text, 0, code)?;
                if matches!(pat, syn::Pat::Ident(_)) {
                    self.bind_capacity(dst, capacity, code);
                }
                return Ok(true);
            }
            None => None,
        };
        let key = self.iterator_name(pat, annotation)?;
        self.capture_cursor(key, pipe, direct, code)?;
        Ok(true)
    }

    pub(super) fn capture_cursor(
        &mut self,
        key: String,
        pipe: Pipeline<'_>,
        direct: Option<Traversal>,
        code: &mut Code,
    ) -> Res<()> {
        let peekable = pipe.peekable(self);
        let mut window = None;
        let walk = match direct {
            Some(walk) => walk,
            None => pipe.traverse(self, None, false, None, Access::Take, Some(&mut window))?,
        };
        let cursor = match window {
            Some(bounds) => bounds.capture(self, walk, code),
            None => Cursor::capture(self, walk, peekable, code)?,
        };
        self.set_iterator(key, cursor);
        Ok(())
    }

    pub(super) fn iterator_name(&self, pat: &syn::Pat, annotation: Option<&Ty>) -> Res<String> {
        let syn::Pat::Ident(id) = pat else {
            return Err("bind an iterator to a name".into());
        };
        let key = id.ident.to_string();
        if annotation.is_some()
            || id.by_ref.is_some()
            || id.subpat.is_some()
            || key == "result"
            || self.env == Some(&key)
            || self.defs.storage.contains_key(&key)
        {
            return Err("use an inferred iterator binding with a fresh name".into());
        }
        Ok(key)
    }

    fn set_iterator(&mut self, key: String, cursor: Cursor) {
        self.names.remove(&key);
        self.handles
            .insert(key, sdk::Handle::Cursor(Rc::new(cursor)));
    }
}

impl Cursor {
    fn capture(
        scope: &mut Scope<'_>,
        walk: Traversal,
        peekable: bool,
        code: &mut Code,
    ) -> Res<Self> {
        let limit = walk.limit;
        let len = Size::length(&walk.size, scope).ok();
        let pull = walk.pull(scope, code, None)?;
        let buffered = peekable.then(|| Local::new(scope, flag(false), code));
        let remaining = len.map(|n| Local::new(scope, n, code));
        Ok(Self {
            pull,
            buffered,
            remaining,
            limit,
            indexed: None,
        })
    }
    fn fill(&self) -> Expr {
        let cached = self.buffered.as_ref().unwrap();
        let fill = pattern::append(cached.set(self.pull.ready.clone()), cached.get());
        select(cached.get(), flag(true), fill)
    }
    pub(super) fn peek(&self) -> Expr {
        slices::checked(self.fill(), self.pull.value.clone())
    }

    pub(super) fn walk(&self, limit: Option<u32>, backwards: bool) -> Res<Traversal> {
        let advance = if backwards {
            self.indexed
                .as_ref()
                .ok_or(
                    "traverse a named iterator forwards or reverse the source before binding it",
                )?
                .back
                .clone()
        } else {
            self.pull.ready.clone()
        };
        let test = if let Some(flagged) = &self.buffered {
            let cached = pattern::append(flagged.set(flag(false)), flag(true));
            select(flagged.get(), cached, advance)
        } else {
            advance
        };
        let mut body = vec![];
        let size = self.remaining.as_ref().map(|n| {
            body.extend(n.change("-"));
            Size::Exact(n.get())
        });
        Ok(Traversal {
            init: vec![],
            test,
            body,
            advance: vec![],
            size,
            limit: limit.or(self.limit),
            item: Some(self.pull.value.clone()),
            place: None,
            depth: self.pull.depth,
        })
    }
}
