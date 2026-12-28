//! SDK tuple adapters. A failed element contributes its own Error to
//! TryFromVal, whereas a bad container tag maps to Value/UnexpectedType.
//! Unpacking a wire tuple still checks the entire arity in the host first.
use super::*;

fn accepts(word: &Expr, ty: &Ty) -> Expr {
    Expr::call(Op::Accepts(ty.clone()), vec![word.clone()], Ty::Bool)
}

fn specific_error(ty: &Ty) -> bool {
    match ty {
        Ty::Result(..) => true,
        Ty::Array(t, _) if **t == Ty::U8 => true,
        Ty::Option(inner) => specific_error(inner),
        Ty::Tuple(parts) => parts.iter().any(specific_error),
        _ => false,
    }
}

fn fields(ty: &Ty, count: u32) -> Res<&[Ty]> {
    match ty {
        Ty::Tuple(parts) => Ok(parts),
        Ty::Void if count == 0 => Ok(&[]),
        _ => Err("the SDK converts () only to or from [Val; 0]".into()),
    }
}

fn encoded(v: Expr, fallible: bool, defs: &Defs) -> Expr {
    if fallible {
        let out = v.ty.clone().outcome(Some(&Ty::Error), defs);
        outcomes::wrap(v, &out)
    } else {
        v
    }
}

impl Scope<'_> {
    // Called only on the failure arm of an existing probe. Never project
    // a tuple unless the tag is right. Its arity was already checked by
    // vec_unpack_to_slice. Stop at the first failed element, just like ?.
    pub(super) fn conversion_failure(&mut self, word: &Expr, target: &Ty) -> Expr {
        let wrong = || value_error(ScErrorCode::UnexpectedType);
        match target {
            Ty::Option(t) => self.conversion_failure(word, t),
            // A Rust byte array has an SDK Error channel distinct from
            // BytesN's ConversionError. The width is the only remaining
            // failure after establishing the Bytes tag.
            Ty::Array(t, _) if **t == Ty::U8 => expr::select(
                accepts(word, &Ty::Bytes),
                value_error(ScErrorCode::UnexpectedSize),
                wrong(),
            ),
            Ty::Result(ok, _) => expr::select(
                accepts(word, &Ty::Error),
                Expr::call(Op::Convert, vec![word.clone()], Ty::Error),
                self.conversion_failure(word, ok),
            ),
            Ty::Tuple(parts) if parts.iter().any(specific_error) => {
                let vector = Ty::Vec(Box::new(Ty::Val));
                let values = Expr::call(Op::Convert, vec![word.clone()], vector.clone());
                let mut result = wrong();
                // The remaining fields can only give UnexpectedType.
                let end = parts.iter().rposition(specific_error).unwrap();
                for (i, ty) in parts[..=end].iter().enumerate().rev() {
                    let mut code = vec![];
                    let field = host_expr(
                        "vec_get",
                        vec![values.clone(), Expr::literal(Ty::U32, i)],
                        Ty::Val,
                    );
                    let value = self.save(field, &mut code);
                    let failed = self.conversion_failure(&value, ty);
                    result =
                        pattern::append(code, expr::select(accepts(&value, ty), result, failed));
                }
                expr::select(accepts(word, &vector), result, wrong())
            }
            _ => wrong(),
        }
    }

    // An argument tuple can contain local types such as &str. Convert
    // each field after evaluating the tuple once. A tuple already in its
    // SDK representation needs no extra projection or allocation.
    pub(in super::super) fn tuple_wire(&mut self, value: Expr) -> Res<Expr> {
        if value.ty.wire_safe().is_ok() {
            return Ok(value);
        }
        let arity = fields(&value.ty, 0)?.len();
        let mut code = vec![];
        let words = self.tuple_words(value, arity, &mut code)?;
        let tuple = Expr::call(Op::Pack(vec![]), words, Ty::Tuple(vec![Ty::Val; arity]));
        Ok(pattern::append(code, tuple))
    }

    fn tuple_words(&mut self, value: Expr, arity: usize, code: &mut Code) -> Res<Vec<Expr>> {
        let tuple = self.save(value, code);
        (0..arity)
            .map(|i| {
                let item = self.project(tuple.clone(), i.to_string())?;
                self.convert_sdk(item, Ty::Val, false)
            })
            .collect()
    }

    // soroban-env-common initializes the entire buffer with VOID and
    // then writes the tuple prefix. Array bounds are local Rust traps.
    pub(super) fn tuple_to_words(&mut self, value: Expr, count: u32, fallible: bool) -> Res<Expr> {
        arrays::bounded(count)?;
        let arity = fields(&value.ty, count)?.len();
        let mut code = vec![];
        let mut words = self.tuple_words(value, arity, &mut code)?;
        if arity > count as usize {
            slices::require(&mut code, Expr::literal(Ty::Bool, 0));
        }
        words.resize(count as usize, Expr::void().expect(&Ty::Val)?);
        let array = arrays::pack(Ty::Val, words);
        Ok(pattern::append(code, encoded(array, fallible, self.defs)))
    }

    // Unlike a wire VecObject an array need not have the same length.
    // Ignore unused slots. Check each conversion before touching the
    // next index, including when a later access is out of bounds.
    pub(super) fn tuple_from_words(
        &mut self,
        value: Expr,
        target: &Ty,
        count: u32,
        fallible: bool,
    ) -> Res<Expr> {
        let parts = fields(target, count)?;
        let mut code = vec![];
        let words = self.save(value, &mut code);
        let mut guards = vec![];
        let mut decoded = vec![];
        for (i, ty) in parts.iter().enumerate() {
            let mut prefix = vec![];
            let raw = if i < count as usize {
                arrays::item(words.clone(), Expr::literal(Ty::U32, i))
            } else {
                slices::require(&mut prefix, Expr::literal(Ty::Bool, 0));
                Expr::void().expect(&Ty::Val)?
            };
            let word = self.save(raw, &mut prefix);
            let element = self.convert_sdk(word.clone(), ty.clone(), false)?;
            if fallible {
                ty.wire_safe()?;
                let failure = self.conversion_failure(&word, ty);
                guards.push((prefix, accepts(&word, ty), failure));
                decoded.push(element);
            } else {
                code.extend(prefix);
                decoded.push(self.save(element, &mut code));
            }
        }
        let tuple = if parts.is_empty() {
            Expr::void()
        } else {
            Expr::call(Op::Pack(vec![]), decoded, target.clone())
        };
        let mut result = encoded(tuple, fallible, self.defs);
        for (prefix, test, error) in guards.into_iter().rev() {
            let failure = outcomes::absent(Some(error), &result.ty);
            result = pattern::append(prefix, expr::select(test, result, failure));
        }
        Ok(pattern::append(code, result))
    }
}
