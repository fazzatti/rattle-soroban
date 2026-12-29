//! A named Option<&mut T> or Result<&mut T, E> retains the evaluated
//! access and its writeback location until the result is consumed. Keep
//! the owner reserved while that guard is live. Success bindings inherit
//! the loan, while a failure arm never projects or writes the payload.
use super::*;
use borrows::{strip, Place};
use syn::{GenericArgument, Pat, PathArguments, Type};
use views::View;

#[derive(Clone, Copy)]
pub(super) struct Guard {
    view: View,
    pub owner: u32,
    depth: usize,
    state: State,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Pending,
    // A method call still needs the loan during argument evaluation.
    Reserved,
    // Pattern matching transfers the loan to the success arm only.
    Matched,
}

struct Extraction<'e> {
    input: &'e E,
    method: Option<&'e syn::ExprMethodCall>,
    slot: u32,
    mode: View,
    failed: bool,
}

impl Guard {
    pub fn reserves(&self, slot: u32) -> bool {
        self.owner == slot && self.state != State::Matched
    }
}

fn owner(view: View) -> u32 {
    match view {
        View::Split(pieces) => pieces[0].mode().place(false).unwrap().slot,
        View::Disjoint(parts) => parts.owner,
        _ => view.place(false).unwrap().slot,
    }
}

impl Scope<'_> {
    fn guard_slot(&self, input: &E) -> Option<u32> {
        let E::Path(p) = strip(input) else {
            return None;
        };
        let id = p.path.get_ident()?;
        let slot = self.names.get(&id.to_string())?.0;
        self.guards.contains_key(&slot).then_some(slot)
    }

    pub(super) fn match_guard(&mut self, input: &E) -> Res<Option<(Expr, View)>> {
        self.guard_value(input, State::Matched)
    }

    fn guard_value(&mut self, input: &E, state: State) -> Res<Option<(Expr, View)>> {
        let Some(slot) = self.guard_slot(input) else {
            return Ok(None);
        };
        let guard = self.guards.get_mut(&slot).unwrap();
        if guard.state != State::Pending {
            return Err("guarded mutable borrow has already been consumed".into());
        }
        if state != State::Pending && self.control.len() != guard.depth {
            return Err("consume a guarded mutable borrow in its original loop or callback".into());
        }
        guard.state = state;
        let mode = guard.view;
        Ok(Some((self.get(slot), mode)))
    }

    fn guard_source(&mut self, input: &E) -> Res<Option<(Expr, View)>> {
        let input = strip(input);
        if let Some(moved) = self.guard_value(input, State::Matched)? {
            return Ok(Some(moved));
        }
        if let E::MethodCall(m) = input {
            let name = m.method.to_string();
            let ty = self.receiver_type(&m.receiver);
            if ty
                .as_ref()
                .and_then(|t| boxed::target(t).data_name())
                .is_some_and(|id| {
                    self.defs
                        .inherent
                        .get(&name)
                        .is_some_and(|owners| owners.contains_key(id))
                })
            {
                return Ok(None);
            }
            if matches!(
                name.as_str(),
                "split_first_mut"
                    | "split_last_mut"
                    | "split_first_chunk_mut"
                    | "split_last_chunk_mut"
                    | "split_at_mut_checked"
            ) {
                return self.split_views(input);
            }
            if name == "as_mut"
                && m.args.is_empty()
                && m.turbofish.is_none()
                && ty.as_ref().and_then(outcomes::parts).is_some()
            {
                let slot = self.writable(&m.receiver)?;
                return Ok(Some((self.get(slot), View::Exclusive(slot))));
            }
        }
        self.mutable_item(input)
    }

    fn guard_reference(&self, syntax: &Type, ty: &Ty) -> bool {
        let Type::Reference(r) = syntax else {
            return false;
        };
        r.mutability.is_some()
            && match r.elem.as_ref() {
                Type::Slice(s) => ty
                    .sequence()
                    .is_some_and(|(t, _)| self.local_type(&s.elem).as_ref() == Ok(t)),
                Type::Path(p) if p.path.is_ident("str") => matches!(ty, Ty::Text(_)),
                t => self.local_type(t).as_ref() == Ok(ty),
            }
    }

    fn guard_annotation(&self, syntax: &Type, ty: &Ty, view: View) -> bool {
        if matches!(syntax, Type::Infer(_)) {
            return true;
        }
        let (ok, err) = outcomes::parts(ty).unwrap();
        let Type::Path(path) = syntax else {
            return false;
        };
        let name = path.path.segments.last().unwrap();
        let PathArguments::AngleBracketed(args) = &name.arguments else {
            return false;
        };
        let Some(GenericArgument::Type(item)) = args.args.first() else {
            return false;
        };
        match err {
            None if name.ident == "Option" && args.args.len() == 1 => {}
            Some(error) if name.ident == "Result" && args.args.len() == 2 => {
                let GenericArgument::Type(e) = &args.args[1] else {
                    return false;
                };
                let matches = match (view, e) {
                    (_, Type::Infer(_)) => true,
                    (View::Exclusive(_), _) => self.guard_reference(e, error),
                    (_, Type::Path(p)) if *error == Ty::Utf8Error => p
                        .path
                        .segments
                        .last()
                        .is_some_and(|s| s.ident == "Utf8Error"),
                    _ => self.local_type(e).as_ref() == Ok(error),
                };
                if !matches {
                    return false;
                }
            }
            _ => return false,
        }
        match (view, item, ok) {
            (View::Split(_), Type::Tuple(pair), Ty::Tuple(parts)) => {
                pair.elems.len() == 2
                    && pair
                        .elems
                        .iter()
                        .zip(parts)
                        .all(|(t, actual)| self.guard_reference(t, actual))
            }
            (View::Disjoint(_), Type::Array(a), Ty::Array(t, n)) => {
                unsigned(&a.len) == Ok(*n) && self.guard_reference(&a.elem, t)
            }
            _ => self.guard_reference(item, ok),
        }
    }

    pub(super) fn bind_guard(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        if init.diverge.is_some() {
            return Ok(false);
        }
        let (pat, annotation) = match &local.pat {
            Pat::Type(t) => (t.pat.as_ref(), Some(t.ty.as_ref())),
            p => (p, None),
        };
        let Pat::Ident(id) = pat else {
            if matches!(pat, Pat::Tuple(_) | Pat::Slice(_)) {
                return self.bind_guard_parts(pat, &init.expr, code);
            }
            return Ok(false);
        };
        let Some((value, view)) = self.guard_source(&init.expr)? else {
            return Ok(false);
        };
        if id.by_ref.is_some() || id.subpat.is_some() || id.mutability.is_some() {
            return Err("bind a guarded mutable borrow to a single immutable name".into());
        }
        if annotation.is_some_and(|t| !self.guard_annotation(t, &value.ty, view)) {
            return Err(
                "guarded borrow annotation must match the mutable payload and error type".into(),
            );
        }
        let slot = self.bind(&id.ident.to_string(), value.ty, false)?;
        self.guards.insert(
            slot,
            Guard {
                view,
                owner: owner(view),
                depth: self.control.len(),
                state: State::Pending,
            },
        );
        code.extend(value.code);
        code.push(Step::Set(slot));
        Ok(true)
    }

    // Status tests borrow the guard. Extracting or mapping the payload
    // transfers it once. Other conversions would erase the writeback path.
    pub(super) fn guard_method(&mut self, receiver: &E, id: &str) -> Res<Option<(Expr, View)>> {
        let Some(slot) = self.guard_slot(receiver) else {
            return Ok(None);
        };
        if id == "err" && matches!(self.guards[&slot].view, View::Exclusive(_)) {
            return Err("match the guarded error to preserve its mutable reference".into());
        }
        let state = match id {
            "is_some" | "is_none" | "is_ok" | "is_err" => State::Pending,
            "unwrap" | "expect" | "unwrap_err" | "expect_err" | "err" | "map" | "map_or"
            | "map_or_else" | "and_then" | "is_some_and" | "is_none_or" | "is_ok_and"
            | "is_err_and" => State::Reserved,
            _ => {
                return Err(format!(
                    "match the guarded mutable borrow before calling {id}"
                ))
            }
        };
        self.guard_value(receiver, state)
    }

    fn guard_parts<'e>(&self, expr: &'e E) -> Option<Extraction<'e>> {
        let (input, method) = match strip(expr) {
            E::MethodCall(m)
                if matches!(
                    m.method.to_string().as_str(),
                    "unwrap" | "expect" | "unwrap_err" | "expect_err"
                ) =>
            {
                (m.receiver.as_ref(), Some(m))
            }
            E::Try(t) => (t.expr.as_ref(), None),
            _ => return None,
        };
        let slot = self.guard_slot(input)?;
        let mode = self.guards[&slot].view;
        let failed = method.is_some_and(|m| m.method.to_string().ends_with("_err"));
        Some(Extraction {
            input,
            method,
            slot,
            mode,
            failed,
        })
    }

    // Resolving a method must not consume the guard. The eventual access
    // below still evaluates the status and obtains its original place.
    pub(super) fn guarded_receiver(&self, expr: &E) -> Option<Ty> {
        let part = self.guard_parts(expr)?;
        part.mode.place(part.failed)?;
        let (ok, error) = outcomes::parts(&self.locals[part.slot as usize])?;
        Some(if part.failed { error? } else { ok }.clone())
    }

    fn unpack_guard(&mut self, expr: &E) -> Res<Option<(Expr, View)>> {
        let Some(Extraction {
            input,
            method,
            mode,
            failed,
            ..
        }) = self.guard_parts(expr)
        else {
            return Ok(None);
        };
        if failed && mode.place(true).is_none() {
            return Ok(None);
        }
        let (v, _) = self.guard_value(input, State::Reserved)?.unwrap();
        let value = if let Some(m) = method {
            if m.turbofish.is_some() {
                return Err("unwrap a guard without type arguments".into());
            }
            self.method(v, &m.method.to_string(), m.args.iter().collect(), None)?
        } else {
            self.propagate_value(v)?
        };
        Ok(Some((value, mode)))
    }

    pub(super) fn guard_access(&mut self, input: &E) -> Res<Option<(Place, Expr)>> {
        let Some((value, mode)) = self.unpack_guard(input)? else {
            return Ok(None);
        };
        let failed =
            matches!(strip(input), E::MethodCall(m) if m.method.to_string().ends_with("_err"));
        let place = mode
            .place(failed)
            .ok_or("destructure guarded pieces in their declared tuple or array pattern")?;
        Ok(Some((place, value)))
    }

    fn bind_guard_parts(&mut self, pat: &Pat, init: &E, code: &mut Code) -> Res<bool> {
        let Some((value, mode)) = self.unpack_guard(init)? else {
            return Ok(false);
        };
        match mode {
            View::Disjoint(parts) => parts.bind(self, pat, value, code)?,
            View::Split([a, b]) => {
                let pair = self.save(value, code);
                let first = self.project(pair.clone(), "0".into())?;
                let second = self.project(pair, "1".into())?;
                self.bind_pieces(pat, [(first, a.mode()), (second, b.mode())], code)?;
            }
            _ => return Err("use a single name for a guarded element or window".into()),
        }
        Ok(true)
    }
}
