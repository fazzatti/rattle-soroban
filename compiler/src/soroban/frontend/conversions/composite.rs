//! A private SDK conversion may sit behind a lazy collection or one of
//! env-common's generic Option, Result and tuple implementations. The
//! outer Rust value must be evaluated exactly once. Only the selected
//! payload and the tuple prefix through the first failure are converted.
use super::*;

impl Defs {
    fn guest_payload(&self, t: &Ty) -> bool {
        match t {
            Ty::LocalRecord(_) | Ty::LocalEnum(_) | Ty::GenericRecord(_) | Ty::GenericEnum(_) => {
                self.guest_item(t)
            }
            _ => self.composite_payload(t),
        }
    }

    pub(in crate::soroban::frontend) fn composite_payload(&self, t: &Ty) -> bool {
        if self.no_user_conversions() {
            return false;
        }
        match t {
            Ty::Vec(_) | Ty::Map(..) => self.guest_collection(t).is_some(),
            Ty::Option(item) | Ty::LocalOption(item) => self.guest_payload(item),
            Ty::Result(item, err) | Ty::LocalResult(item, err) => {
                err.contract_error(self) && self.guest_payload(item)
            }
            Ty::Tuple(fields) => fields.iter().any(|t| self.guest_payload(t)),
            _ => false,
        }
    }

    pub(in crate::soroban) fn guest_write(&self, t: &Ty) -> bool {
        self.val_encoder(t) || self.composite_payload(t)
    }

    pub(in crate::soroban) fn guest_read(&self, t: &Ty) -> bool {
        self.val_decoder(t) || self.composite_payload(t)
    }
}

fn accepts(word: &Expr, ty: &Ty) -> Expr {
    Expr::call(Op::Accepts(ty.clone()), vec![word.clone()], Ty::Bool)
}

fn words_array(t: &Ty) -> Option<u32> {
    match t {
        Ty::Array(k, n) if **k == Ty::Val => Some(*n),
        _ => None,
    }
}

impl Scope<'_> {
    // Only called in a selected error arm. ConversionError has a fixed
    // value. ScError and contract errors already carry the exact error
    // word. Infallible cannot supply a reachable failure.
    pub(in super::super) fn associated_error(&self, attempt: &Expr, err: &Ty) -> Res<Expr> {
        match err {
            Ty::ConversionError(_) => Ok(from_conversion_error()),
            Ty::CodecError => self.codec_into_error(outcomes::error(attempt, err)),
            Ty::Error => Ok(outcomes::error(attempt, err)),
            _ => Ok(outcomes::error(attempt, err).array_view(Ty::Error)),
        }
    }

    // Use the exact SDK error type even when an infallible blanket impl
    // immediately unwraps it. Rejected values never reach that unwrap's
    // success projection.
    pub(super) fn composite_conversion(
        &mut self,
        source: Expr,
        target: Ty,
        fallible: bool,
    ) -> Res<Expr> {
        if let Some(wire) = self.defs.guest_collection(&source.ty) {
            if target == Ty::Val {
                return self.convert_sdk(source.array_view(wire), target, fallible);
            }
            if matches!(&wire, Ty::Vec(_)) && target == wire {
                return Ok(infallible(source.array_view(target), fallible));
            }
        }
        if let Some(wire) = self.defs.guest_collection(&target) {
            if matches!(wire, Ty::Vec(_)) && source.ty == wire {
                return Ok(infallible(source.array_view(target), fallible));
            }
            if source.ty == Ty::Val {
                // Vec and Map validate the object tag, not each member.
                let mut code = vec![];
                let word = self.save(source, &mut code);
                let test = accepts(&word, &wire);
                let decoded = Expr::call(Op::Convert, vec![word], wire).array_view(target);
                let result = if fallible {
                    let success = converted(decoded, true);
                    let failure = outcomes::absent(None, &success.ty);
                    expr::select(test, success, failure)
                } else {
                    decoded
                };
                return Ok(pattern::append(code, result));
            }
        }
        let from = source.ty.clone();
        let reply = match (&from, &target) {
            (Ty::Tuple(fields), Ty::Val) => self.guest_tuple(source, fields, None, true)?,
            (Ty::Val, Ty::Tuple(fields)) => self.guest_tuple(source, fields, None, false)?,
            (Ty::Tuple(fields), t) if words_array(t).is_some() => {
                self.guest_tuple(source, fields, words_array(t), true)?
            }
            (t, Ty::Tuple(fields)) if words_array(t).is_some() => {
                self.guest_tuple(source, fields, words_array(t), false)?
            }
            (Ty::Val, t) => self.guest_choice(source, t, false)?,
            (t, Ty::Val) => self.guest_choice(source, t, true)?,
            _ => {
                return Err(format!(
                    "convert {from:?} through Val before using it as {target:?}"
                ))
            }
        };
        if fallible {
            Ok(reply)
        } else {
            self.method(reply, "unwrap", vec![], Some(&target))
        }
    }

    fn guest_choice(&mut self, source: Expr, choice: &Ty, encode: bool) -> Res<Expr> {
        let local = choice.clone().local(self.defs);
        let (item, err) =
            outcomes::parts(&local).expect("a composite choice is an Option or Result");
        let mut code = vec![];
        let outer = self.save(source, &mut code);
        let (active, attempt) = if encode {
            let payload = outcomes::get(&outer, item);
            let op = if err.is_some() {
                "try_from_val"
            } else {
                "try_into_val"
            };
            (
                outcomes::present(&outer),
                self.convert_with(op, payload, Ty::Val)?,
            )
        } else {
            let sentinel = if err.is_some() {
                accepts(&outer, &Ty::Error)
            } else {
                Expr::call(Op::IsVal(None), vec![outer.clone()], Ty::Bool)
            };
            (
                self.arithmetic("==", sentinel, Expr::literal(Ty::Bool, 0))?,
                self.convert_sdk(outer.clone(), item.clone(), true)?,
            )
        };
        let mut prefix = vec![];
        let checked = self.save(attempt, &mut prefix);
        let (ok, failure) = outcomes::parts(&checked.ty).unwrap();
        let failure = failure.unwrap();
        let result = if encode { Ty::Val } else { local.clone() };
        let error = if err.is_some() { &Ty::Error } else { failure };
        let result = result.outcome(Some(error), self.defs);
        let value = outcomes::get(&checked, ok);
        let payload = if encode {
            value
        } else {
            outcomes::wrap(value, &local)
        };
        let success = outcomes::wrap(payload, &result);
        let rejected = if err.is_some() {
            self.associated_error(&checked, failure)?
        } else {
            outcomes::error(&checked, failure)
        };
        let rejected = outcomes::absent(Some(rejected), &result);
        let present = pattern::append(
            prefix,
            expr::select(outcomes::present(&checked), success, rejected),
        );
        let absent = match (encode, err) {
            (true, None) => outcomes::wrap(Expr::void().expect(&Ty::Val)?, &result),
            (true, Some(t)) => {
                outcomes::wrap(outcomes::error(&outer, t).expect(&Ty::Val)?, &result)
            }
            (false, None) => outcomes::wrap(outcomes::absent(None, &local), &result),
            (false, Some(t)) => {
                let sdk = Expr::call(Op::Convert, vec![outer.clone()], Ty::Error);
                let user = Expr::call(Op::Convert, vec![outer.clone()], t.clone());
                let valid = outcomes::wrap(outcomes::absent(Some(user), &local), &result);
                let invalid = outcomes::absent(Some(sdk), &result);
                expr::select(accepts(&outer, t), valid, invalid)
            }
        };
        Ok(pattern::append(code, expr::select(active, present, absent)))
    }

    fn guest_tuple(
        &mut self,
        source: Expr,
        fields: &[Ty],
        width: Option<u32>,
        encode: bool,
    ) -> Res<Expr> {
        if let Some(n) = width {
            arrays::bounded(n)?;
        }
        let mut code = vec![];
        let source = self.save(source, &mut code);
        let mut arms = vec![];
        let mut values = vec![];
        let mut work = vec![];
        // vec_unpack_to_slice checks exact arity before the first field.
        // A fixed Rust [Val; N] instead checks each access as it occurs.
        let words = Ty::Tuple(vec![Ty::Val; fields.len()]);
        let input = if !encode && width.is_none() {
            let checked = Expr::call(Op::Convert, vec![source.clone()], words.clone());
            self.save(checked, &mut work)
        } else {
            source.clone()
        };
        for (i, t) in fields.iter().enumerate() {
            let offset = i as u32;
            let past = width.is_some_and(|n| offset >= n);
            let attempt = if encode {
                let item = self.project(input.clone(), i.to_string())?;
                let op = if width.is_some() {
                    "try_from_val"
                } else {
                    "try_into_val"
                };
                self.convert_with(op, item, Ty::Val)?
            } else {
                let raw = if past {
                    slices::require(&mut work, Expr::literal(Ty::Bool, 0));
                    Expr::void().expect(&Ty::Val)?
                } else if width.is_some() {
                    arrays::item(input.clone(), Expr::literal(Ty::U32, offset))
                } else {
                    self.project(input.clone(), i.to_string())?
                };
                self.convert_sdk(raw, t.clone(), true)?
            };
            let attempt = self.save(attempt, &mut work);
            let (ok, err) = outcomes::parts(&attempt.ty).unwrap();
            arms.push((
                std::mem::take(&mut work),
                outcomes::present(&attempt),
                self.associated_error(&attempt, err.unwrap())?,
            ));
            if encode && past {
                // Rust evaluates the RHS before checking the array index.
                slices::require(&mut work, Expr::literal(Ty::Bool, 0));
                break;
            }
            values.push(outcomes::get(&attempt, ok));
        }
        let value = match (encode, width) {
            (true, Some(n)) => {
                values.resize(n as usize, Expr::void().expect(&Ty::Val)?);
                arrays::pack(Ty::Val, values)
            }
            (true, None) => Expr::call(Op::Pack(vec![]), values, words).expect(&Ty::Val)?,
            (false, _) => {
                let tuple = Ty::Tuple(values.iter().map(|v| v.ty.clone()).collect());
                Expr::call(Op::Pack(vec![]), values, tuple)
            }
        };
        let output = value.ty.clone().outcome(Some(&Ty::Error), self.defs);
        let mut result = pattern::append(work, outcomes::wrap(value, &output));
        for (prefix, test, error) in arms.into_iter().rev() {
            let failure = outcomes::absent(Some(error), &output);
            result = pattern::append(prefix, expr::select(test, result, failure));
        }
        if !encode && width.is_none() {
            let wrong = outcomes::absent(Some(from_conversion_error()), &output);
            result = expr::select(accepts(&source, &Ty::Vec(Box::new(Ty::Val))), result, wrong);
        }
        Ok(pattern::append(code, result))
    }
}
