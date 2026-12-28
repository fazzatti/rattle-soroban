//! Local growable vectors use persistent Soroban objects. Keep the Rust
//! type separate from SDK Vec, especially for u8, reference iteration,
//! removal results and the absence of a contract representation.
pub(super) mod capacity;
pub(super) mod deque;
mod filter;
mod fusion;
mod grow;
pub(super) mod list;
pub(super) mod ownership;
pub(super) mod priority;
mod ranges;
pub(super) mod spare;
use super::*;
use arrays::{item, len, view};
use calls::host_expr;
use expr::select;
use pattern::append;
use slices::{assign, calc, compare, num, raw, require, storage};
use syn::{GenericArgument, PathArguments};

pub(super) fn is_vec(p: &syn::Path) -> bool {
    p.segments.len() == 2 && p.segments[0].ident == "alloc" && p.segments[1].ident == "vec"
}

pub(super) fn unknown(init: &E) -> bool {
    match borrows::strip(init) {
        E::Macro(m) => is_vec(&m.mac.path) && m.mac.tokens.is_empty(),
        E::Call(c) => matches!(
            path(&c.func).as_deref(),
            Ok("alloc::vec::Vec::new"
                | "alloc::vec::Vec::default"
                | "alloc::vec::Vec::with_capacity"
                | "alloc::collections::BinaryHeap::new"
                | "alloc::collections::BinaryHeap::default"
                | "alloc::collections::BinaryHeap::with_capacity"
                | "alloc::collections::LinkedList::new"
                | "alloc::collections::LinkedList::default"
                | "alloc::collections::VecDeque::new"
                | "alloc::collections::VecDeque::default"
                | "alloc::collections::VecDeque::with_capacity")
        ),
        _ => false,
    }
}

pub(super) fn ty(t: &Ty) -> Ty {
    Ty::HeapVec(Box::new(t.clone()))
}

pub(in crate::soroban) fn empty(t: &Ty) -> Expr {
    let v = if *t == Ty::U8 {
        host_expr("bytes_new", vec![], Ty::Bytes)
    } else {
        host_expr("vec_new", vec![], Ty::Vec(Box::new(t.clone())))
    };
    v.array_view(ty(t))
}

fn word(value: Expr) -> Expr {
    if value.ty == Ty::U8 {
        Expr::call(Op::IntCast, vec![value], Ty::U32)
    } else {
        value
    }
}

pub(super) fn pushed(base: Expr, value: Expr) -> Expr {
    let op = if value.ty == Ty::U8 {
        "bytes_push"
    } else {
        "vec_push_back"
    };
    let output = base.ty.clone();
    let v = view(base);
    let ty = v.ty.clone();
    host_expr(op, vec![v, word(value)], ty).array_view(output)
}

fn hinted(hint: Option<&Ty>) -> Option<&Ty> {
    match hint {
        Some(Ty::HeapVec(t)) => Some(t),
        _ => None,
    }
}

impl Scope<'_> {
    pub(super) fn heap_literal(&mut self, m: &syn::Macro, hint: Option<&Ty>) -> Res<Expr> {
        let t = hinted(hint);
        if m.tokens.is_empty() {
            return Ok(empty(t.unwrap_or(&Ty::Void)));
        }
        let body = &m.tokens;
        let array = syn::parse2::<E>(quote::quote!([#body])).map_err(|e| e.to_string())?;
        self.heap_from(&array, t)
    }

    fn heap_from(&mut self, input: &E, t: Option<&Ty>) -> Res<Expr> {
        let hint = match input {
            E::Array(a) => t.map(|t| Ty::Array(Box::new(t.clone()), a.elems.len() as u32)),
            E::Repeat(r) => {
                let n = unsigned(&r.len)?;
                t.map(|t| Ty::Array(Box::new(t.clone()), n))
            }
            _ => None,
        };
        let arr = self.expr(input, hint.as_ref())?;
        let arr = if boxed::slice_type(&arr.ty) {
            boxed::peel(arr)
        } else {
            arr
        };
        let (elem, _) = arr
            .ty
            .sequence()
            .ok_or("construct a local vector from a Rust array or slice")?;
        if t.is_some_and(|t| t != elem) {
            return Err("wrong alloc vector element type".into());
        }
        let out = ty(elem);
        Ok(arr.array_view(out))
    }

    pub(super) fn heap_type(&self, args: &PathArguments) -> Res<Option<Ty>> {
        match args {
            PathArguments::None => return Ok(None),
            PathArguments::AngleBracketed(g) if g.args.len() == 1 => {
                if let GenericArgument::Type(t) = &g.args[0] {
                    if matches!(t, syn::Type::Infer(_)) {
                        return Ok(None);
                    }
                    let elem = self.local_type(t)?;
                    elem.valid(self.defs)?;
                    elem.general_value()?;
                    return Ok(Some(elem));
                }
            }
            _ => {}
        }
        Err("alloc::vec::Vec needs exactly one element type".into())
    }

    pub(super) fn heap_call(&mut self, c: &syn::ExprCall, hint: Option<&Ty>) -> Res<Option<Expr>> {
        let E::Path(p) = &*c.func else {
            return Ok(None);
        };
        let seg = &p.path.segments;
        if path(&c.func).as_deref() == Ok("alloc::collections::binary_heap::PeekMut::pop") {
            return self.pop_priority_guard(c).map(Some);
        }
        if types::alloc_heap(&p.path) {
            return self.priority_constructor(c, &p.path, hint).map(Some);
        }
        if types::alloc_list(&p.path) {
            return self.list_constructor(c, &p.path, hint).map(Some);
        }
        let deque = types::alloc_deque(&p.path);
        if !(types::alloc_vec(&p.path) || deque)
            || seg.len() != 4
            || p.qself.is_some()
            || !seg[3].arguments.is_none()
        {
            return Ok(None);
        }
        let explicit = self.heap_type(&seg[2].arguments)?;
        let t = explicit.as_ref().or_else(|| match hint {
            Some(Ty::HeapDeque(t)) if deque => Some(&**t),
            _ => hinted(hint),
        });
        let name = seg[3].ident.to_string();
        let args = c.args.iter().collect::<Args>();
        let data = match (name.as_str(), args.as_slice()) {
            ("new" | "default", []) => empty(t.unwrap_or(&Ty::Void)),
            ("from", [source]) => {
                let data = if !deque && self.priority_input(source) {
                    let value = self.expr(source, None)?;
                    let elem = value.ty.sequence_storage().unwrap().0;
                    if t.is_some_and(|expected| expected != elem) {
                        return Err("wrong BinaryHeap element type for Vec".into());
                    }
                    let target = ty(elem);
                    value.array_view(target)
                } else {
                    self.heap_from(source, t)?
                };
                if let Some(&(owner, _)) = path(borrows::strip(source))
                    .ok()
                    .as_ref()
                    .and_then(|s| self.names.get(s))
                {
                    if matches!(
                        self.locals[owner as usize],
                        Ty::HeapVec(_) | Ty::HeapDeque(_) | Ty::BinaryHeap(_)
                    ) || self.owns_boxed_slice(owner)
                    {
                        self.consume_allocation(owner)?;
                    }
                }
                data
            }
            ("with_capacity", [n]) => self.with_capacity(t.unwrap_or(&Ty::Void), n)?,
            _ if deque => return Err(format!("unsupported VecDeque constructor {name}")),
            _ => return Err(format!("unsupported alloc::vec::Vec constructor {name}")),
        };
        if deque {
            let item = data.ty.sequence().unwrap().0.clone();
            Ok(Some(data.array_view(Ty::HeapDeque(Box::new(item)))))
        } else {
            Ok(Some(data))
        }
    }

    pub(super) fn heap_update(
        &mut self,
        index: u32,
        t: &Ty,
        base: Expr,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<Expr>> {
        let name = m.method.to_string();
        let args = m.args.iter().collect::<Args>();
        let mut code = vec![];
        let mut result = Expr::void();
        let (prefix, repr) = storage(&base);
        let operation = |op: &str, params: Vec<Expr>| {
            host_expr(&format!("{prefix}_{op}"), params, repr.clone()).array_view(base.ty.clone())
        };
        let part = |lo, hi| raw(&base, lo, hi).array_view(base.ty.clone());
        let next = match (name.as_str(), args.as_slice()) {
            (
                "reserve" | "reserve_exact" | "try_reserve" | "try_reserve_exact" | "shrink_to"
                | "shrink_to_fit",
                _,
            ) => return self.manage_capacity(index, t, m).map(Some),
            ("clear", []) => empty(t),
            ("push", [_]) | ("insert", [_, _]) => {
                return Ok(Some(self.heap_insert(index, t, m, false)?.1));
            }
            ("pop_if", [predicate]) => return self.pop_if(index, predicate).map(Some),
            ("resize" | "resize_with", [_, _]) => return self.resize_heap(index, t, m).map(Some),
            ("dedup" | "dedup_by" | "dedup_by_key" | "retain" | "retain_mut", _) => {
                let limit = expr::loop_bound(&m.attrs)?;
                return self.keep_elements(index, t, m, None, limit).map(Some);
            }
            ("extend_from_within", [E::Range(range)]) => {
                let bounds = self.slice_range(range, &base, &mut code)?;
                let source = bounds.read(base.clone(), false, &mut code);
                operation("append", vec![view(base.clone()), view(source)])
            }
            ("pop", []) => {
                let ok = compare(">", len(&base), num(0));
                let last = calc("-", len(&base), num(1));
                result = self.save(
                    slices::checked(ok.clone(), item(base.clone(), last.clone())),
                    &mut code,
                );
                select(ok, part(num(0), last), base.clone())
            }
            ("remove" | "swap_remove", [arg]) => {
                let i = self.expr(arg, Some(&Ty::U32))?;
                let pos = self.save(i, &mut code);
                arrays::guard(&mut code, &pos, &base);
                result = self.save(item(base.clone(), pos.clone()), &mut code);
                if name == "remove" {
                    operation("del", vec![view(base.clone()), pos])
                } else {
                    let last = calc("-", len(&base), num(1));
                    let swapped = arrays::put(base.clone(), pos, item(base.clone(), last.clone()));
                    raw(&swapped, num(0), last).array_view(base.ty.clone())
                }
            }
            ("truncate" | "split_off", [arg]) => {
                let i = self.expr(arg, Some(&Ty::U32))?;
                let pos = self.save(i, &mut code);
                let valid = compare("<=", pos.clone(), len(&base));
                let first = part(num(0), pos.clone());
                if name == "split_off" {
                    require(&mut code, valid);
                    result = self.save(part(pos, len(&base)), &mut code);
                    first
                } else {
                    select(valid, first, base.clone())
                }
            }
            ("append", [arg]) => {
                let (other, source) = self.mutable_place(arg)?;
                if other.slot == index {
                    return Err("append needs a distinct source vector".into());
                }
                self.inference.constrain(&base, &source.ty);
                self.inference.constrain(&source, &base.ty);
                let source = self.save(source.expect(&base.ty)?, &mut code);
                other.store(self, empty(t), &mut code);
                operation("append", vec![view(base.clone()), view(source)])
            }
            ("extend_from_slice", [arg]) => {
                if self.undecided(&m.receiver) {
                    let input = match borrows::strip(arg) {
                        E::Reference(r) => &*r.expr,
                        e => e,
                    };
                    let source = self.expr(input, None)?;
                    if let Some((elem, _)) = source.ty.sequence() {
                        self.inference.constrain(&base, &ty(elem));
                    }
                    return Err("give the alloc vector an element type".into());
                }
                let source = self.sequence_arg(&base, arg, &mut code)?;
                operation("append", vec![view(base.clone()), view(source)])
            }
            ("extend", [arg]) => {
                self.check_extension(index, arg)?;
                let limit = expr::loop_bound(&m.attrs)?;
                return self.extend_heap(index, arg, limit, true).map(Some);
            }
            _ => return Ok(None),
        };
        assign(&mut code, index, next);
        Ok(Some(append(code, result)))
    }
}
