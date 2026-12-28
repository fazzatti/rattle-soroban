//! Structural kernel for a single forward traversal of an immutable
//! SDK vector copy. It is used on source instructions and lifted Wasm.
use super::*;

const INVALID: &str = "expected a forward vector snapshot with a fixed index increment";

pub(super) fn slot(index: u32, ty: Ty) -> Expr {
    Expr::one(ty, Step::Get(index))
}

pub(super) fn equal(value: Expr, zero: Expr) -> Expr {
    Expr::call(Op::Arithmetic("==".into()), vec![value, zero], Ty::Bool)
}

pub(super) fn length(source: u32, element: &Ty) -> Expr {
    Expr::call(
        Op::Host("vec_len".into()),
        vec![slot(source, Ty::Vec(Box::new(element.clone())))],
        Ty::U32,
    )
}

// Exact early return with a declared contract error. No user code runs
// on the failure arm, and the continuation cannot skip a later signer.
pub(super) fn rejection(code: &[Step], condition: Expr, ret: &Ty, leave: Step) -> bool {
    let [test @ .., Step::If(denied, pass)] = code else {
        return false;
    };
    let Ty::Result(ok, error) = ret else {
        return false;
    };
    let [Step::Call(Call {
        op: Op::Literal(n), ..
    }), ..] = &denied[..]
    else {
        return false;
    };
    let mut exit = Expr::call(
        Op::Failure,
        vec![Expr::literal(*error.clone(), n)],
        ret.clone(),
    )
    .code;
    exit.push(leave);
    **ok == Ty::Void && test == condition.code && *denied == exit && *pass == Expr::void().code
}

pub(super) struct Pass<'a> {
    element: &'a Ty,
    pub(super) source: u32,
    pub(super) test: &'a Code,
    pub(super) body: &'a Code,
    pub(super) work: &'a [Step],
}

impl<'a> Pass<'a> {
    pub(super) fn parse(
        code: &'a [Step],
        collection: u32,
        source: u32,
        element: &'a Ty,
    ) -> Res<Self> {
        let [init @ .., Step::While(test, body), Step::Drop] = code else {
            return Err(INVALID.into());
        };
        let (cursor, limit, item) = (source + 1, source + 2, source + 3);
        let mut start = vec![Step::Get(collection), Step::Set(source)];
        start.extend(Expr::literal(Ty::U32, 0).code);
        start.push(Step::Set(cursor));
        start.extend(length(source, element).code);
        start.push(Step::Set(limit));
        let index = slot(cursor, Ty::U32);
        let condition = Expr::call(
            Op::Arithmetic("<".into()),
            vec![index.clone(), slot(limit, Ty::U32)],
            Ty::Bool,
        );
        if init != start || *test != condition.code {
            return Err(INVALID.into());
        }
        let mut fetch = Expr::call(
            Op::Host("vec_get".into()),
            vec![
                slot(source, Ty::Vec(Box::new(element.clone()))),
                index.clone(),
            ],
            element.clone(),
        )
        .code;
        fetch.push(Step::Set(item));
        let mut advance = vec![Step::Drop];
        advance.extend(
            Expr::call(
                Op::Arithmetic("+".into()),
                vec![index, Expr::literal(Ty::U32, 1)],
                Ty::U32,
            )
            .code,
        );
        advance.push(Step::Set(cursor));
        advance.extend(Expr::void().code);
        let work = body
            .strip_prefix(&fetch[..])
            .and_then(|body| body.strip_suffix(&advance[..]))
            .ok_or(INVALID)?;
        // A final semicolon discards a unit and synthesizes a new one.
        let work = work
            .strip_suffix(&[Step::Drop, Expr::void().code.remove(0)])
            .unwrap_or(work);
        Ok(Self {
            element,
            source,
            test,
            body,
            work,
        })
    }

    pub(super) fn replay(&self, code: &mut Code, collection: u32) {
        code.extend([Step::Get(collection), Step::Set(self.source)]);
        code.extend(length(self.source, self.element).code);
        code.push(Step::Set(self.source + 2));
        let condition = Expr {
            ty: Ty::Bool,
            code: self.test.clone(),
        };
        code.extend(Expr::call(Op::Assert, vec![condition], Ty::Void).code);
        code.push(Step::Drop);
        code.extend_from_slice(self.body);
        code.push(Step::Drop);
    }
}
