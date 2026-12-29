//! Collect callable arguments separately from ordinary value inputs.
//! Capture setup still occupies the argument's original position, so a
//! moved closure observes precisely the side effects that precede it.
use super::*;
use parse::callables::{Kind, Parameter};
use specialize::Input;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(super) struct Rule {
    kind: Kind,
    mutable: bool,
    depth: usize,
    consumed: Rc<Cell<bool>>,
    shared_reference: bool,
}

impl Rule {
    pub(super) fn needs_mut(&self) -> bool {
        self.kind == Kind::Mutable && !self.mutable
    }

    pub(super) fn invoke(&self, depth: usize) -> Res<()> {
        if self.kind == Kind::Once {
            if depth > self.depth || self.consumed.replace(true) {
                return Err("an FnOnce parameter can only be invoked once outside a loop".into());
            }
        } else if self.consumed.get() {
            return Err("a moved callback parameter cannot be reused".into());
        }
        Ok(())
    }

    pub(super) fn repeated(&self) -> Res<()> {
        if self.kind == Kind::Once {
            return Err("an FnOnce parameter can only be invoked once outside a loop".into());
        }
        Ok(())
    }

    pub(super) fn borrow(&self, mutable: bool) -> Res<Self> {
        if self.consumed.get()
            || self.kind == Kind::Once
            || (self.kind == Kind::Mutable && (!mutable || !self.mutable))
        {
            return Err("callback bound does not permit this borrow".into());
        }
        Ok(Self {
            shared_reference: !mutable,
            consumed: Rc::default(),
            ..self.clone()
        })
    }

    // Even a reusable Fn does not imply Copy. Passing the value into
    // another helper transfers its lexical binding. Reborrowing leaves
    // the original binding and the same captured state in place.
    pub(super) fn consume(&self, depth: usize) -> Res<Self> {
        if self.shared_reference {
            return Ok(self.clone());
        }
        if depth > self.depth || self.consumed.replace(true) {
            return Err(
                "a moved callback parameter cannot be reused in a loop or another call".into(),
            );
        }
        Ok(Self {
            consumed: Rc::default(),
            ..self.clone()
        })
    }
}

#[derive(Default)]
pub(in crate::soroban::frontend) struct Captures {
    args: BTreeMap<usize, (Rc<Bound>, Expr)>,
}

impl Captures {
    pub fn inputs<'a>(&'a self, args: &[Input<'a>]) -> Vec<Input<'a>> {
        args.iter()
            .enumerate()
            .map(|(i, arg)| {
                self.args
                    .get(&i)
                    .map_or(*arg, |(_, init)| Input::Value(init))
            })
            .collect()
    }
}

fn unref(ty: &syn::Type) -> &syn::Type {
    match ty {
        syn::Type::Reference(r) => &r.elem,
        t => t,
    }
}

fn output(fn_type: &syn::ReturnType) -> Option<&syn::Type> {
    match fn_type {
        syn::ReturnType::Type(_, t) => Some(t),
        syn::ReturnType::Default => None,
    }
}

fn reference(ty: &syn::Type) -> Option<bool> {
    if let syn::Type::Reference(r) = ty {
        Some(r.mutability.is_some())
    } else {
        None
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn prepare_callbacks(
        &mut self,
        body: &parse::Body,
        args: &[Input],
        params: &mut generic::Parameters,
    ) -> Res<Captures> {
        let mut captures = Captures::default();
        for (&i, spec) in &body.callbacks.slots {
            let Input::Source(source) = args[i] else {
                return Err("pass a closure or function directly to this helper".into());
            };
            let mut code = vec![];
            let f = if let Some(callback) = self.captured(source) {
                self.transfer_callback(callback, source, &mut code)?
            } else {
                let closure = match borrows::strip(source) {
                    E::Closure(f) => f.clone(),
                    E::Path(path) => {
                        // An adapter delegates ordinary name, mode and
                        // specialization checks to the existing call path.
                        let names = (0..spec.signature.inputs.len())
                            .map(|i| {
                                syn::Ident::new(
                                    &format!("__cb_arg_{i}"),
                                    path.path.segments[0].ident.span(),
                                )
                            })
                            .collect::<Vec<_>>();
                        syn::parse_quote!(|#(#names),*| #path(#(#names),*))
                    }
                    _ => return Err("pass a named callback, local function or closure".into()),
                };
                let f = self.bind_closure(closure, &mut code, &mut BTreeMap::new(), 0)?;
                if let Ok(id) = path(source) {
                    if let Some(sig) = self.defs.functions.get(&id) {
                        let sig = sig.rust_call(&id, self.defs)?;
                        count(&id, spec.signature.inputs.len(), sig.args.len())?;
                        *f.signature.borrow_mut() = Some((
                            sig.args.iter().map(|(_, t)| t.clone()).collect(),
                            sig.ret.clone(),
                        ));
                    }
                }
                f
            };
            let closure = &f.expr;
            count(
                "callback",
                closure.inputs.len(),
                spec.signature.inputs.len(),
            )?;
            let signature = f.signature.borrow().clone();
            for (pos, (p, t)) in closure
                .inputs
                .iter()
                .zip(&spec.signature.inputs)
                .enumerate()
            {
                let known = if let syn::Pat::Type(p) = p {
                    Some(self.local_type(unref(&p.ty))?)
                } else {
                    signature.as_ref().map(|(types, _)| types[pos].clone())
                };
                if let Some(known) = known {
                    params.infer(unref(t), &known, &self.defs.names)?;
                }
            }
            if let Some(expected) = output(&spec.signature.output) {
                let known = if let Some(t) = output(&closure.output) {
                    Some(self.local_type(t)?)
                } else {
                    signature.map(|(_, ret)| ret)
                };
                if let Some(known) = known {
                    params.infer(expected, &known, &self.defs.names)?;
                }
            }
            captures.args.insert(i, (f, Expr { ty: Ty::Void, code }));
        }
        Ok(captures)
    }

    pub(in crate::soroban::frontend) fn check_callbacks(
        &self,
        body: &parse::Body,
        captures: Captures,
    ) -> Res<BTreeMap<String, sdk::Handle>> {
        let mut handles = BTreeMap::new();
        for (i, (f, _)) in captures.args {
            let spec = &body.callbacks.slots[&i];
            let bound = self.require_callback(f, spec)?;
            handles.insert(spec.name.clone(), sdk::Handle::Callback(bound));
        }
        Ok(handles)
    }

    fn require_callback(&self, mut f: Rc<Bound>, spec: &Parameter) -> Res<Rc<Bound>> {
        let bound = Rc::make_mut(&mut f);
        if let Some(prior) = &bound.rule {
            if prior.kind > spec.kind {
                return Err("callback bound does not permit this use".into());
            }
        }
        let closure = &mut bound.expr;
        let mut input = vec![];
        let types = &spec.signature.inputs;
        for (i, (p, t)) in closure.inputs.iter_mut().zip(types).enumerate() {
            let ty = self.local_type(unref(t))?;
            ty.valid(self.defs)?;
            if reference(t) == Some(true) && i + 1 != types.len() {
                return Err("put a single mutable callback argument last".into());
            }
            if let syn::Pat::Type(actual) = p {
                if reference(&actual.ty) != reference(t)
                    || self.local_type(unref(&actual.ty))? != ty
                {
                    return Err(
                        "closure parameter does not match the helper's callback bound".into(),
                    );
                }
            } else {
                *p = syn::Pat::Type(syn::PatType {
                    attrs: vec![],
                    pat: Box::new(p.clone()),
                    colon_token: Default::default(),
                    ty: Box::new(t.clone()),
                });
            }
            input.push(ty);
        }
        let ret = output(&spec.signature.output)
            .map(|out| self.local_type(out))
            .transpose()?
            .unwrap_or(Ty::Void);
        ret.valid(self.defs)?;
        if let Some(actual) = output(&closure.output) {
            if self.local_type(actual)? != ret {
                return Err("closure return does not match the helper's callback bound".into());
            }
        }
        let signature = (input, ret);
        if bound
            .signature
            .borrow()
            .as_ref()
            .is_some_and(|s| *s != signature)
        {
            return Err("a closure must use one inferred signature".into());
        }
        *bound.signature.borrow_mut() = Some(signature);
        bound.shared |= spec.kind == Kind::Shared;
        bound.rule = Some(Rule {
            kind: spec.kind,
            mutable: spec.mutable,
            depth: self.control.len() + 1,
            consumed: Rc::default(),
            shared_reference: false,
        });
        Ok(f)
    }
}

// Recover result-only type parameters from unambiguous Rust expressions.
// This walk reads syntax only. Lowering the closure speculatively could
// consume a guard or a second callback before its actual invocation.
impl Scope<'_> {
    pub(in crate::soroban::frontend) fn infer_callback_outputs(
        &self,
        body: &parse::Body,
        captures: &Captures,
        params: &mut generic::Parameters,
    ) -> Res<()> {
        for (&index, (f, _)) in &captures.args {
            let sig = &body.callbacks.slots[&index].signature;
            let Some(pattern) = output(&sig.output) else {
                continue;
            };
            if params.argument(pattern, self.defs).is_some() {
                continue;
            }
            let mut inputs = BTreeMap::new();
            for (pat, ty) in f.expr.inputs.iter().zip(&sig.inputs) {
                let pat = match pat {
                    syn::Pat::Type(p) => &*p.pat,
                    p => p,
                };
                if let syn::Pat::Ident(p) = pat {
                    if reference(ty).is_none() {
                        if let Some(t) = params.argument(ty, self.defs) {
                            inputs.insert(p.ident.to_string(), t);
                        }
                    }
                }
            }
            if let Some(t) = self.callback_type(&f.expr.body, &inputs) {
                params.infer(pattern, &t, &self.defs.names)?;
            }
        }
        Ok(())
    }

    fn callback_type(&self, e: &E, inputs: &BTreeMap<String, Ty>) -> Option<Ty> {
        use syn::{BinOp as Op, Lit};
        let infer = |expr| self.callback_type(expr, inputs);
        match borrows::strip(e) {
            E::Path(p) => inputs.get(&p.path.get_ident()?.to_string()).cloned(),
            E::Cast(c) => self.local_type(&c.ty).ok(),
            E::Lit(l) => match &l.lit {
                Lit::Int(n) => Ty::simple(n.suffix()),
                Lit::Bool(_) => Some(Ty::Bool),
                Lit::Char(_) => Some(Ty::Char),
                _ => None,
            },
            E::Binary(b) => match b.op {
                Op::And(_)
                | Op::Or(_)
                | Op::Eq(_)
                | Op::Ne(_)
                | Op::Ge(_)
                | Op::Gt(_)
                | Op::Le(_)
                | Op::Lt(_) => Some(Ty::Bool),
                Op::Add(_) | Op::Sub(_) | Op::Mul(_) | Op::Div(_) | Op::Rem(_) => infer(&b.left)
                    .or_else(|| infer(&b.right))
                    .filter(|t| t.integer().is_some()),
                Op::Shl(_) | Op::Shr(_) => infer(&b.left),
                _ => None,
            },
            E::Tuple(t) if !t.elems.is_empty() => Some(Ty::Tuple(
                t.elems.iter().map(infer).collect::<Option<Vec<_>>>()?,
            )),
            E::Block(b) => match b.block.stmts.as_slice() {
                [syn::Stmt::Expr(e, None)] => infer(e),
                _ => None,
            },
            _ => None,
        }
    }
}
