//! The SDK derives conversions for each #[contracterror] enum. A decoded
//! variant is itself an Error word, so Result needs a separate success bit.
use super::*;

impl Scope<'_> {
    // Error::try_from examines only the tag. Unlike Result<T, Error>,
    // the success payload is itself an Error. Keep the discriminant private
    // and synthesize ConversionError on failure, discarding the bad input.
    pub(super) fn error_from_val(&mut self, raw: Expr) -> Expr {
        let mut code = vec![];
        let raw = self.save(raw, &mut code);
        let accepted = Expr::call(Op::Accepts(Ty::Error), vec![raw.clone()], Ty::Bool);
        let output = Ty::LocalResult(Box::new(Ty::Error), Box::new(CONVERSION_ERROR));
        let ok = Expr::call(Op::Convert, vec![raw], Ty::Error);
        let no = Expr::void().array_view(CONVERSION_ERROR);
        let result = expr::select(
            accepted,
            outcomes::wrap(ok, &output),
            outcomes::absent(Some(no), &output),
        );
        pattern::append(code, result)
    }

    // The SDK collapses every non-contract error to a single Abort variant.
    // Use a private non-contract word for it, never a public ScError value.
    pub(in super::super) fn invoke_abort() -> Expr {
        Expr::call(
            Op::MakeError(ScErrorType::Context as u32),
            vec![Expr::literal(Ty::U32, ScErrorCode::InternalError as u32)],
            Ty::InvokeError,
        )
    }

    // The caller binds the Error once. Preserve every Contract(code),
    // and give all other invocations the same private Abort encoding.
    pub(in super::super) fn invoke_error(input: Expr) -> Expr {
        let contract = Expr::call(
            Op::ErrorIs(ScErrorType::Contract as u32),
            vec![input.clone()],
            Ty::Bool,
        );
        let word = Expr::call(Op::Representation, vec![input], Ty::InvokeError);
        expr::select(contract, word, Self::invoke_abort())
    }

    // Match From<xdr::Error> for Error. Depth and length limits are the
    // last two variants of the private unit encoding in frontend/xdr.rs.
    pub(super) fn codec_into_error(&self, value: Expr) -> Res<Expr> {
        let limit = self.arithmetic(">=", value.array_view(Ty::U32), Expr::literal(Ty::U32, 5))?;
        let exceeded = Expr::call(
            Op::MakeError(ScErrorType::Context as u32),
            vec![Expr::literal(Ty::U32, ScErrorCode::ExceededLimit as u32)],
            Ty::Error,
        );
        Ok(expr::select(
            limit,
            exceeded,
            value_error(ScErrorCode::InvalidInput),
        ))
    }

    pub(super) fn contract_error_conversion(&mut self, req: Request<'_>) -> Res<Expr> {
        let Request {
            arg,
            source,
            target,
            fallible,
            ..
        } = req;
        if let E::Tuple(pair) = borrows::strip(arg) {
            if target == Ty::Error && pair.elems.len() == 2 {
                let error =
                    self.sdk_error("from_type_and_code", &[&pair.elems[0], &pair.elems[1]])?;
                return Ok(infallible(error, fallible));
            }
        }
        let value = self.expression(arg, source.as_ref())?;
        if let Some(expected) = source {
            if expected != value.ty {
                return Err(format!("expected {expected:?}, got {:?}", value.ty));
            }
        }
        let depth = self.reference_depth(arg);
        if target == Ty::Error && fallible && value.ty == Ty::Val && depth <= 1 {
            return Ok(self.error_from_val(value));
        }
        if value.ty == Ty::ScError && target == Ty::Error {
            if depth != 0 {
                return Err("expected an owned ScError for Error".into());
            }
            return Ok(infallible(value.array_view(Ty::Error), fallible));
        }
        if depth == 0 {
            if value.ty == Ty::CodecError && target == Ty::Error {
                return Ok(infallible(self.codec_into_error(value)?, fallible));
            }
            // These conversions erase the source information. Evaluate its
            // effects exactly once even when the new value is a constant.
            let replacement = match (&value.ty, &target) {
                (Ty::Error | Ty::CodecError, &CONVERSION_ERROR) => {
                    Some(Expr::void().array_view(CONVERSION_ERROR))
                }
                // The SDK explicitly maps every Error to Unsupported.
                (Ty::Error, Ty::CodecError) => {
                    Some(Expr::literal(Ty::U32, 1).array_view(Ty::CodecError))
                }
                (&CONVERSION_ERROR, Ty::Error) => Some(from_conversion_error()),
                _ => None,
            };
            if let Some(replacement) = replacement {
                let mut code = value.code;
                code.push(Step::Drop);
                return Ok(pattern::append(code, infallible(replacement, fallible)));
            }
        }
        let derived = |t: &Ty| matches!(t, Ty::Named(_)) && t.contract_error(self.defs);
        if !fallible && matches!(target, Ty::Error | Ty::InvokeError) && derived(&value.ty) {
            return Ok(Expr::call(Op::Representation, vec![value], target));
        }
        if !fallible
            && target == Ty::InvokeError
            && value.ty == Ty::Error
            && !matches!(borrows::strip(arg), E::Reference(_))
        {
            let mut code = vec![];
            let input = self.save(value, &mut code);
            return Ok(pattern::append(code, Self::invoke_error(input)));
        }
        if fallible && derived(&target) && matches!(value.ty, Ty::Error | Ty::InvokeError) {
            let mut code = vec![];
            let input = self.save(value, &mut code);
            let result = target.clone().outcome(Some(&input.ty), self.defs);
            // The existing SDK error adapter compares the entire word to
            // the declared codes, including the Contract category.
            let accepted = Expr::call(Op::Accepts(target.clone()), vec![input.clone()], Ty::Bool);
            let variant = Expr::call(Op::Representation, vec![input.clone()], target);
            let yes = outcomes::wrap(variant, &result);
            let no = outcomes::absent(Some(input), &result);
            return Ok(pattern::append(code, expr::select(accepted, yes, no)));
        }
        Err(format!(
            "no generated contract error conversion from {:?} to {target:?}",
            value.ty
        ))
    }
}
