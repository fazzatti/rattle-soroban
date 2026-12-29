//! Safe construction of uninitialized boxed storage. A cell has no
//! readable payload until write produces one. A slice reserves a checked
//! length, with the same exclusive initialized windows as spare Vec space.
use super::*;
use sdk::Handle;
use slices::{compare, num, require};
use syn::{Pat, Type};

fn uninit(ty: &Type, slice: bool) -> Res<&Type> {
    let err = "use Box<MaybeUninit<T>> or Box<[MaybeUninit<T>]> for this allocation";
    let ty = match (ty, slice) {
        (Type::Slice(s), true) => &*s.elem,
        (t, false) => t,
        _ => return Err(err.into()),
    };
    let Type::Path(p) = ty else {
        return Err(err.into());
    };
    let item = p.path.segments.last().unwrap();
    if item.ident != "MaybeUninit" || p.qself.is_some() {
        return Err(err.into());
    }
    super::pointee(item)?.ok_or_else(|| err.to_owned())
}

fn scratch_type(ty: &Type, slice: bool) -> Res<&Type> {
    if let Type::Path(p) = ty {
        if p.qself.is_none() && types::alloc_box(&p.path) && p.path.segments.len() == 3 {
            return uninit(
                super::pointee(&p.path.segments[2])?.ok_or("specify a boxed scratch type")?,
                slice,
            );
        }
    }
    Err("expected a boxed scratch annotation".into())
}

impl Scope<'_> {
    fn scratch_element(&self, t: &Type) -> Res<Ty> {
        let t = self.local_type(t)?;
        t.valid(self.defs)?;
        t.general_value()?;
        if t == Ty::Void {
            return Err("a boxed scratch element needs storage".into());
        }
        Ok(t)
    }

    pub(in crate::soroban::frontend) fn bind_boxed_scratch(
        &mut self,
        local: &syn::Local,
        code: &mut Code,
    ) -> Res<bool> {
        let Some(init) = &local.init else {
            return Ok(false);
        };
        let E::Call(c) = strip(&init.expr) else {
            return Ok(false);
        };
        let Some((head, method)) = operation(c) else {
            return Ok(false);
        };
        let name = method.ident.to_string();
        let slice = match name.as_str() {
            "new_uninit" | "new_zeroed" => false,
            "new_uninit_slice" | "new_zeroed_slice" => true,
            _ => return Ok(false),
        };
        if self.spec || init.diverge.is_some() || !method.arguments.is_none() {
            return Err("bind boxed scratch directly in the body using Box::<T>".into());
        }
        count(&name, c.args.len(), usize::from(slice))?;
        let mut element = match (pointee(head)?, slice) {
            (Some(Type::Slice(s)), true) => Some(self.scratch_element(&s.elem)?),
            (Some(_), true) => return Err("use Box::<[T]> for an uninitialized slice".into()),
            (Some(t), false) => Some(self.scratch_element(t)?),
            (None, _) => None,
        };
        let pat = match &local.pat {
            Pat::Type(p) => {
                let t = self.scratch_element(scratch_type(&p.ty, slice)?)?;
                if element.as_ref().is_some_and(|x| x != &t) {
                    return Err("boxed scratch element types must agree".into());
                }
                element = Some(t);
                &*p.pat
            }
            p => p,
        };
        let Pat::Ident(id) = pat else {
            return Err("bind boxed scratch to a local name".into());
        };
        if id.by_ref.is_some() || id.subpat.is_some() {
            return Err("bind boxed scratch directly to one local".into());
        }
        let key = id.ident.to_string();
        let mutable = id.mutability.is_some();
        let handle = if slice {
            let t = element.ok_or("specify Box::<[T]> or an explicit boxed scratch slice type")?;
            let stride = position::stride(&t)
                .map_err(|_| "boxed scratch slices require a known wasm32 element layout")?;
            let limit = (i32::MAX as u32).checked_div(stride).unwrap_or(u32::MAX);
            let amount = self.expr(&c.args[0], Some(&Ty::U32))?;
            let length = self.bind(&key, Ty::U32, mutable)?;
            slices::assign(code, length, amount);
            require(code, compare("<=", self.get(length), num(limit)));
            Handle::Spare(self.spare_storage(length, length, Box::new(t), mutable))
        } else {
            let slot = self.bind(&key, element.unwrap_or(Ty::Void), mutable)?;
            Handle::Scratch(super::super::scratch::Scratch {
                slot,
                count: None,
                mutable,
                boxed: true,
            })
        };
        self.names.remove(&key);
        self.handles.insert(key, handle);
        Ok(true)
    }

    pub(super) fn write_box(
        &mut self,
        head: &syn::PathSegment,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        count("Box::write", c.args.len(), 2)?;
        if self.spec {
            return Err("initialize boxed scratch in the contract body".into());
        }
        let mut expected = pointee(head)?
            .map(|t| self.scratch_element(uninit(t, false)?))
            .transpose()?;
        let cell = strip(&c.args[0]);
        let actual = if let Some(s) = self.scratch(cell).filter(|s| s.boxed) {
            self.consume_allocation(s.slot)?;
            let ty = self.locals[s.slot as usize].clone();
            (ty != Ty::Void).then_some(ty)
        } else if let E::Call(inner) = cell {
            let Some((ty, op)) = operation(inner) else {
                return Err("Box::write needs boxed uninitialized storage".into());
            };
            if !matches!(op.ident.to_string().as_str(), "new_uninit" | "new_zeroed")
                || !op.arguments.is_none()
            {
                return Err("Box::write needs Box::new_uninit() or Box::new_zeroed()".into());
            }
            count("boxed scratch constructor", inner.args.len(), 0)?;
            pointee(ty)?.map(|t| self.scratch_element(t)).transpose()?
        } else {
            return Err("Box::write consumes an uninitialized box".into());
        };
        if let Some(t) = actual {
            if expected.as_ref().is_some_and(|x| x != &t) {
                return Err("Box::write element type disagrees with its allocation".into());
            }
            expected = Some(t);
        }
        let value = self.expr(
            &c.args[1],
            expected.as_ref().or_else(|| hint.and_then(super::inner)),
        )?;
        value.ty.general_value()?;
        Ok(wrap(value))
    }
}
