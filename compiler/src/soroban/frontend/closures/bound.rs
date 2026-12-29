//! A named closure has one captured environment and one inferred signature.
//! Its body is still lowered into the caller, with private return targets.
use super::*;
use std::{cell::RefCell, rc::Rc};

type Inferred = Rc<RefCell<Option<(Vec<Ty>, Ty)>>>;

#[derive(Clone)]
pub(in crate::soroban::frontend) struct Bound {
    pub(super) expr: syn::ExprClosure,
    pub(super) names: BTreeMap<String, (u32, bool)>,
    pub(super) handles: BTreeMap<String, sdk::Handle>,
    pub(super) moved: BTreeSet<String>,
    pub(super) loans: BTreeSet<u32>,
    pub(super) signature: Inferred,
    pub(super) rule: Option<parameters::Rule>,
    pub(super) shared: bool,
    associated: Option<String>,
}

impl Bound {
    pub(in crate::soroban::frontend) fn syntax(&self) -> &syn::ExprClosure {
        &self.expr
    }

    pub(in crate::soroban::frontend) fn inferred(&self) -> Option<(Vec<Ty>, Ty)> {
        self.signature.borrow().clone()
    }

    // A nested named callback can write its own private move captures.
    // Look through the lexical graph, checking each environment once.
    fn writes_capture(&self, code: &Code, seen: &mut BTreeSet<*const Bound>) -> bool {
        seen.insert(self) && (
            self.names.values().any(|(slot, mutable)| *mutable && assignment::writes_local(code, *slot))
            || self.loans.iter().any(|slot| assignment::writes_local(code, *slot))
            || self.handles.values().any(|handle| {
                matches!(handle, sdk::Handle::Callback(f) if f.writes_capture(code, seen))
            })
        )
    }
}

impl Scope<'_> {
    pub(in crate::soroban::frontend) fn bind_closure(
        &mut self,
        mut f: syn::ExprClosure,
        code: &mut Code,
        release: &mut BTreeMap<u32, usize>,
        end: usize,
    ) -> Res<Rc<Bound>> {
        let mut names = self.names.clone();
        let captures = |name: &str| references(&f, name);
        let by_value = f.capture.is_some();
        let mut moved = BTreeSet::new();
        let mut loans = BTreeSet::new();
        let mut handles = self.handles.clone();
        if let Some(name) = self.env {
            handles.entry(name.to_owned()).or_insert(sdk::Handle::Env);
        }
        // Capturing an ordinary local must not also capture the
        // environment that the local currently shadows.
        handles.retain(|name, _| {
            (self.env != Some(name.as_str()) || !names.contains_key(name)) && captures(name)
        });
        names.retain(|name, _| captures(name));
        for (name, handle) in &mut handles {
            match handle {
                sdk::Handle::Spare(view) => {
                    loans.insert(view.owner);
                }
                sdk::Handle::Callback(callback) => {
                    loans.extend(callback.loans.iter().copied());
                    if by_value && !callback.moved.is_empty() {
                        moved.insert(name.clone());
                        *callback = self.copy_closure(Rc::clone(callback), code, &mut 256)?;
                    }
                }
                _ => {}
            }
        }
        for (name, (slot, mutable)) in &mut names {
            if self.guards.contains_key(slot) {
                return Err("consume a guarded mutable borrow before capturing it".into());
            }
            if !*mutable {
                continue;
            }
            self.available(*slot)?;
            if let Some(reference) = self.aliases.get(slot) {
                if by_value {
                    return Err("a move closure cannot capture a mutable reference".into());
                }
                loans.insert(reference.slot);
            } else if by_value {
                *slot = self.duplicate_capture(*slot, code);
                moved.insert(name.clone());
            }
        }
        for &slot in &loans {
            self.release_after(release, slot, end);
        }
        f.capture = None;
        Ok(Rc::new(Bound {
            expr: f,
            names,
            handles,
            moved,
            loans,
            signature: Rc::default(),
            rule: None,
            shared: false,
            associated: self.associated.clone(),
        }))
    }

    pub(in crate::soroban::frontend) fn captured(&self, func: &E) -> Option<Rc<Bound>> {
        let func = match borrows::strip(func) {
            E::Reference(r) => borrows::strip(&r.expr),
            f => f,
        };
        if let sdk::Handle::Callback(f) = self.handle(func)? {
            Some(f)
        } else {
            None
        }
    }

    pub(in crate::soroban::frontend) fn closure_call(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let bound = self.captured(&c.func);
        if let Some(rule) = bound.as_ref().and_then(|f| f.rule.as_ref()) {
            if rule.needs_mut() {
                return Err("bind an FnMut parameter with mut to call it".into());
            }
            if let E::Reference(reference) = borrows::strip(&c.func) {
                rule.borrow(reference.mutability.is_some())?;
            }
            rule.invoke(self.control.len())?;
        }
        let f = match &bound {
            Some(f) => &f.expr,
            None => match borrows::strip(&c.func) {
                E::Closure(f) => f,
                _ => return Ok(None),
            },
        };
        count("callback", c.args.len(), f.inputs.len())?;
        let known = bound.as_ref().and_then(|f| f.inferred());
        let mut args = vec![];
        let mut references = vec![];
        let mut exclusive = None;
        for (i, (arg, pat)) in c.args.iter().zip(&f.inputs).enumerate() {
            let mut expected = known.as_ref().map(|(args, _)| args[i].clone());
            let mut depth = self.reference_depth(arg);
            if let syn::Pat::Type(input) = pat {
                let mut ty = &*input.ty;
                if bound.as_ref().is_some_and(|cb| cb.rule.is_some()) {
                    let borrowed = depth > 0 || matches!(borrows::strip(arg), E::Reference(_));
                    if borrowed != matches!(ty, syn::Type::Reference(_)) {
                        return Err("callback argument does not match its reference mode".into());
                    }
                }
                depth = 0;
                while let syn::Type::Reference(t) = ty {
                    if t.mutability.is_some() {
                        if i + 1 != c.args.len() || depth != 0 {
                            return Err("put a single mutable callback argument last".into());
                        }
                        exclusive = Some(self.mutable_place(arg)?);
                    }
                    depth += 1;
                    ty = &*t.elem;
                }
                expected = Some(self.local_type(ty)?);
            }
            references.push(depth);
            args.push(match &exclusive {
                Some((_, v)) => v.clone(),
                None => self.expr(arg, expected.as_ref())?,
            });
        }
        let ret = known.as_ref().map(|(_, t)| t).or(hint);
        let place = exclusive.map(|(p, _)| (args.len() - 1, p));
        if let Some(callback) = bound.as_ref() {
            return self
                .invoke_bound(
                    Rc::clone(callback),
                    args,
                    &references,
                    ret,
                    place.as_slice(),
                )
                .map(Some);
        }
        self.inline_closure(f, args, &references, ret, None, place.as_slice())
            .map(Some)
    }

    pub(super) fn invoke_bound(
        &mut self,
        f: Rc<Bound>,
        values: Vec<Expr>,
        references: &[usize],
        hint: Option<&Ty>,
        places: &[(usize, borrows::Place)],
    ) -> Res<Expr> {
        self.inline_calls += 1;
        if self.inline_calls > 256 {
            return Err("at most 256 named callback expansions per function".into());
        }
        let names = std::mem::replace(&mut self.names, f.names.clone());
        let handles = std::mem::replace(&mut self.handles, f.handles.clone());
        let env = self.env.take();
        let associated = std::mem::replace(&mut self.associated, f.associated.clone());
        let args = values.iter().map(|v| v.ty.clone()).collect();
        let known = f.inferred();
        let expected = known
            .as_ref()
            .filter(|_| f.rule.is_some())
            .map(|(_, t)| t)
            .or(hint);
        let result = self.inline_closure(&f.expr, values, references, expected, None, places)?;
        if f.shared && f.writes_capture(&result.code, &mut BTreeSet::new()) {
            return Err("an Fn callback cannot mutate captured state".into());
        }
        let signature = (args, result.ty.clone());
        if f.signature
            .borrow_mut()
            .replace(signature.clone())
            .is_some_and(|prev| prev != signature)
        {
            return Err("a closure must use one inferred signature".into());
        }
        self.names = names;
        self.handles = handles;
        self.env = env;
        self.associated = associated;
        Ok(result)
    }
}
