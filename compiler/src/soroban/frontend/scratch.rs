//! Safe operations on a local MaybeUninit. There is no instruction for
//! reading its previous contents. A write initializes every element of the
//! returned reference before the caller can inspect it.
use super::*;
use borrows::{strip, Place};
use sdk::Handle;
use slices::{assign, compare, num, require};

#[derive(Clone, Copy)]
pub(super) struct Scratch {
    pub slot: u32,
    pub count: Option<u32>,
    pub mutable: bool,
    pub boxed: bool,
}

fn element(path: &syn::PathSegment) -> Res<Option<&syn::Type>> {
    match &path.arguments {
        syn::PathArguments::None => Ok(None),
        syn::PathArguments::AngleBracketed(a) if a.args.len() == 1 => {
            if let syn::GenericArgument::Type(ty) = &a.args[0] {
                return Ok((!matches!(ty, syn::Type::Infer(_))).then_some(ty));
            }
            Err("MaybeUninit expects an element type".into())
        }
        _ => Err("MaybeUninit expects one element type".into()),
    }
}

impl Scope<'_> {
    pub(super) fn scratch(&self, e: &E) -> Option<Scratch> {
        let Handle::Scratch(s) = self.handles.get(&path(strip(e)).ok()?)? else {
            return None;
        };
        Some(*s)
    }

    pub(super) fn bind_scratch(&mut self, local: &syn::Local, code: &mut Code) -> Res<bool> {
        if self.bind_boxed_scratch(local, code)? {
            return Ok(true);
        }
        let Some(init) = &local.init else {
            return Ok(false);
        };
        let (call, size) = match strip(&init.expr) {
            E::Repeat(r) => (strip(&r.expr), Some(&*r.len)),
            x => (x, None),
        };
        let E::Call(c) = call else { return Ok(false) };
        let E::Path(p) = strip(&c.func) else {
            return Ok(false);
        };
        if p.qself.is_some() || self.defs.types.contains_key("MaybeUninit") {
            return Ok(false);
        }
        let parts = p.path.segments.iter().collect::<Vec<_>>();
        let (head, method) = match parts.as_slice() {
            [h, m] if h.ident == "MaybeUninit" => (*h, *m),
            [pre, h, m] if pre.ident == "mem" && h.ident == "MaybeUninit" => (*h, *m),
            _ => return Ok(false),
        };
        let op = method.ident.to_string();
        if !matches!(op.as_str(), "uninit" | "zeroed" | "new") || !method.arguments.is_none() {
            return Err("use MaybeUninit::uninit(), zeroed() or new(value)".into());
        }
        count(&op, c.args.len(), usize::from(op == "new"))?;
        let n = size.map(unsigned).transpose()?;
        if let Some(n) = n {
            arrays::bounded(n)?
        }
        let mut inner = element(head)?.map(|t| self.local_type(t)).transpose()?;
        let binding = if let syn::Pat::Type(p) = &local.pat {
            let ty = match (&*p.ty, n) {
                (syn::Type::Array(a), Some(n)) if unsigned(&a.len)? == n => &*a.elem,
                (t, None) => t,
                _ => return Err("scratch array length does not match its initializer".into()),
            };
            let syn::Type::Path(ty) = ty else {
                return Err("use a MaybeUninit annotation".into());
            };
            let segment = ty
                .path
                .segments
                .last()
                .filter(|x| x.ident == "MaybeUninit")
                .ok_or("use a MaybeUninit annotation")?;
            if let Some(t) = element(segment)? {
                let t = self.local_type(t)?;
                if inner.as_ref().is_some_and(|v| *v != t) {
                    return Err("conflicting scratch element types".into());
                }
                inner = Some(t);
            }
            &*p.pat
        } else {
            &local.pat
        };
        let syn::Pat::Ident(id) = binding else {
            return Err("bind MaybeUninit to a name".into());
        };
        if id.subpat.is_some() || id.by_ref.is_some() || init.diverge.is_some() {
            return Err("bind MaybeUninit directly".into());
        }
        // [new(expr); 0] must still evaluate expr once, including traps.
        if let Some(arg) = c.args.first() {
            let value = self.expr(arg, inner.as_ref())?;
            inner = Some(value.ty);
            code.extend(value.code);
            code.push(Step::Drop);
        }
        let ty = if let Some(t) = inner {
            t.valid(self.defs)?;
            t.general_value()?;
            if t == Ty::Void {
                return Err("a scratch element needs storage".into());
            }
            if let Some(n) = n {
                Ty::Slice(Box::new(t), n)
            } else {
                t
            }
        } else {
            // This placeholder is never read. Its first write fixes the type.
            Ty::Void
        };
        let name = id.ident.to_string();
        let mutable = id.mutability.is_some();
        let slot = self.bind(&name, ty, mutable)?;
        self.names.remove(&name);
        self.handles.insert(
            name,
            Handle::Scratch(Scratch {
                slot,
                count: n,
                mutable,
                boxed: false,
            }),
        );
        Ok(true)
    }

    pub(super) fn scratch_write(&mut self, m: &syn::ExprMethodCall) -> Res<Option<(Place, Expr)>> {
        let Some(s) = self.scratch(&m.receiver) else {
            return self.write_spare(m);
        };
        let op = m.method.to_string();
        if !matches!(
            op.as_str(),
            "write" | "write_copy_of_slice" | "write_clone_of_slice"
        ) {
            return Ok(None);
        }
        if !s.mutable || self.spec || m.turbofish.is_some() {
            return Err(
                "initialize a mutable scratch binding with inferred write arguments in the body"
                    .into(),
            );
        }
        self.available(s.slot)?;
        count(&op, m.args.len(), 1)?;
        let ty = self.locals[s.slot as usize].clone();
        let known = (ty != Ty::Void).then_some(&ty);
        let mut code = vec![];
        let value=match (s.count,op.as_str()){
            (None,"write")=>self.expr(&m.args[0],known)?,
            (Some(n),"write_copy_of_slice"|"write_clone_of_slice")=>{
                let arg=&m.args[0];
                let mut src=strip(arg);
                if let E::Reference(r)=src{src=strip(&r.expr)}
                // Pass the element hint to an unsuffixed literal, including [].
                let hint=match (known,src){
                    (Some(Ty::Slice(t,_)),E::Array(a))=>Some(Ty::Array(t.clone(),a.elems.len() as u32)),
                    (Some(Ty::Slice(t,_)),E::Repeat(r))=>Some(Ty::Array(t.clone(),unsigned(&r.len)?)),
                    _=>None,
                };
                let input=self.expr(arg,hint.as_ref())?;
                let (t,_)=input.ty.sequence().ok_or("write a slice of initialized elements")?;
                let out=Ty::Slice(Box::new(t.clone()),n);
                if known.is_some_and(|v|*v!=out){return Err("scratch element types must match".into())}
                let input=self.save(input,&mut code);
                require(&mut code,compare("==",arrays::len(&input),num(n)));
                input.array_view(out)
            }
            _=>return Err("use write for one cell and write_copy_of_slice or write_clone_of_slice for an array".into()),
        };
        value.ty.general_value()?;
        if value.ty == Ty::Void {
            return Err("a scratch element needs storage".into());
        }
        if known.is_none() {
            self.locals[s.slot as usize] = value.ty.clone();
        }
        assign(&mut code, s.slot, value);
        Ok(Some((
            Place::whole(s.slot),
            pattern::append(code, self.get(s.slot)),
        )))
    }
}
