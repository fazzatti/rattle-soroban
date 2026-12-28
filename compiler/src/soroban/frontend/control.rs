//! Rust returns, residuals and loop exits. Lexical scopes target result
//! blocks. Wasm label depths are computed after expansion of bounded loops.
use super::*;

#[derive(Clone)]
pub(super) struct Target {
    kind: Kind,
    ty: Option<Ty>,
}

#[derive(Clone)]
enum Kind {
    Callback,
    Break(Option<String>),
    Continue(Option<String>),
}

impl Target {
    pub(super) fn stop(label: Option<&syn::Label>, ty: Option<&Ty>) -> Self {
        Self {
            kind: Kind::Break(label.map(|l| l.name.ident.to_string())),
            ty: ty.cloned(),
        }
    }
}

pub(super) fn reaches(code: &[Step], depth: u32) -> bool {
    code.iter().any(|s| match s {
        Step::Leave(n) => *n >= depth,
        Step::Block(body) => reaches(body, depth + 1),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            reaches(a, depth) || reaches(b, depth)
        }
        _ => false,
    })
}

/// Keep scopes crossed by a branch. Elide the other blocks so straight
/// line callbacks and ordinary loops have no new runtime instructions.
pub(super) fn scoped(code: Code) -> Code {
    if reaches(&code, 0) {
        vec![Step::Block(code)]
    } else {
        code
    }
}

impl Scope<'_> {
    pub(super) fn callback_body(&mut self, body: &E, hint: Option<&Ty>) -> Res<Expr> {
        self.control.push(Target {
            kind: Kind::Callback,
            ty: hint.cloned(),
        });
        let v = self.expr(body, hint)?;
        let ty = self.control.pop().unwrap().ty;
        let result = match ty {
            None => v,
            Some(t) if matches!(v.code.last(), Some(Step::Leave(0))) => Expr {
                ty: t,
                code: v.code,
            },
            Some(t) => v.expect(&t)?,
        };
        Ok(Expr {
            ty: result.ty,
            code: scoped(result.code),
        })
    }

    // A callback owns its returns, even inside an outer loop or callback.
    pub(super) fn destination(&self) -> (Option<Ty>, Step) {
        for (depth, target) in self.control.iter().rev().enumerate() {
            if matches!(target.kind, Kind::Callback) {
                return (target.ty.clone(), Step::Leave(depth as u32));
            }
        }
        (Some(self.sig.ret.clone()), Step::Return)
    }

    pub(super) fn infer_destination(&mut self, ty: Ty) {
        if let Some(target) = self
            .control
            .iter_mut()
            .rev()
            .find(|t| matches!(t.kind, Kind::Callback))
        {
            target.ty = Some(ty);
        }
    }

    // SDK contract wrappers serialize only the completed Rust return.
    // A callback or private helper may still inspect Some(Void) or Ok(Error).
    pub(super) fn sparse_output(&self) -> Option<Ty> {
        if self.sig.public {
            self.sparse_local(&self.sig.ret)
        } else {
            None
        }
    }

    pub(super) fn export_sparse(&mut self, value: Expr) -> Res<Expr> {
        // IntoValForContractFn forwards the resulting word. A downcast
        // here would eagerly reject an undeclared error in Ok(raw).
        let word = self.convert_sdk(value, Ty::Val, false)?;
        Ok(word.array_view(self.sig.ret.clone()))
    }

    pub(super) fn return_value(&mut self, value: Option<&E>, hint: Option<&Ty>) -> Res<Expr> {
        let (ty, step) = self.destination();
        let output = if matches!(step, Step::Return) {
            self.sparse_output()
        } else {
            None
        };
        let mut v = match value {
            Some(e) => self.initializer(
                e,
                output.as_ref().or(ty.as_ref()),
                self.pointer_return && matches!(step, Step::Return),
                false,
            )?,
            None => Expr::void(),
        };
        if let Some(local) = output {
            v = self.export_sparse(v.expect(&local)?)?;
        }
        if let Some(t) = ty {
            v = v.expect(&t)?;
        } else {
            self.infer_destination(v.ty.clone());
        }
        v.code.push(step);
        v.ty = hint.cloned().unwrap_or(Ty::Void);
        Ok(v)
    }

    pub(super) fn jump(
        &mut self,
        label: Option<&syn::Lifetime>,
        operand: Option<&E>,
        resume: bool,
        hint: Option<&Ty>,
    ) -> Res<Expr> {
        let name = label.map(|l| l.ident.to_string());
        let Some((depth, target)) = self
            .control
            .iter()
            .rev()
            .take_while(|t| !matches!(t.kind, Kind::Callback))
            .enumerate()
            .find(|(_, t)| match &t.kind {
                Kind::Continue(n) if resume => name.is_none() || *n == name,
                Kind::Break(n) if !resume => name.is_none() || *n == name,
                _ => false,
            })
        else {
            return Err("break or continue needs a matching enclosing loop".into());
        };
        let mut v = if !resume {
            let expected = target.ty.clone();
            let v = match operand {
                Some(e) => self.expr(e, expected.as_ref())?,
                None => Expr::void(),
            };
            if let Some(t) = expected {
                v.expect(&t)?
            } else {
                let i = self.control.len() - 1 - depth;
                self.control[i].ty = Some(v.ty.clone());
                v
            }
        } else {
            Expr::void()
        };
        v.code.push(Step::Leave(depth as u32));
        v.ty = hint.cloned().unwrap_or(Ty::Void);
        Ok(v)
    }

    /// A continue bypasses the rest of the iteration, but still advances
    /// a for-loop's index. A break leaves the entire expansion.
    pub(super) fn loop_body(
        &mut self,
        label: Option<&syn::Label>,
        body: &syn::Block,
        ty: Option<&Ty>,
    ) -> Res<(Code, Ty)> {
        let name = label.map(|l| l.name.ident.to_string());
        self.control.push(Target::stop(label, ty));
        self.control.push(Target {
            kind: Kind::Continue(name),
            ty: Some(Ty::Void),
        });
        let step = self.block(body, Some(&Ty::Void))?;
        self.control.pop();
        let result = self.control.pop().unwrap().ty;
        Ok((step.code, result.unwrap_or(Ty::Void)))
    }
}
