use super::*;
use calls::host_expr;
use iterators::Local;
use slices::{calc, compare, num};

// Vec and Map use try_iter(), so a heterogeneous host collection produces
// error entries in place of elements that fail to decode.
// Keep the raw words in local slots. In particular, do not allocate a guest
// Result or tuple just to inspect it while formatting.
impl Scope<'_> {
    pub(super) fn debug_collection(&mut self, value: Expr) -> Res<Expr> {
        let (prefix, len) = if matches!(value.ty, Ty::Map(..)) {
            ("Map(", "map_len")
        } else {
            ("Vec(", "vec_len")
        };
        let mut code = vec![];
        let length = host_expr(len, vec![value.clone()], Ty::U32);
        let end = Local::new(self, length, &mut code);
        let index = Local::new(self, num(0), &mut code);
        let output = Local::new(self, text(prefix), &mut code);
        let mut body = vec![];
        let mut read = |op: &str, ty: &Ty| {
            let word = host_expr(op, vec![value.clone(), index.get()], Ty::Val);
            let word = self.save(word, &mut body);
            let valid = Expr::call(Op::Accepts(ty.clone()), vec![word.clone()], Ty::Bool);
            let item = Expr::call(Op::Convert, vec![word], ty.clone());
            (valid, item)
        };
        let wide = matches!(&value.ty, Ty::Vec(t)
            if matches!(**t, Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128));
        let (valid, success) = match &value.ty {
            Ty::Map(key, val) => {
                // Read both coordinates at this position, then check the
                // value only if the key converted successfully.
                let (a, k) = read("map_key_by_pos", key);
                let (b, v) = read("map_val_by_pos", val);
                let valid = select(a, b, Expr::literal(Ty::Bool, 0));
                let pair = joined(vec![
                    text("Ok(("),
                    self.debug_value(k)?,
                    text(", "),
                    self.debug_value(v)?,
                    text("))"),
                ]);
                (valid, pair)
            }
            Ty::Vec(t) if wide || !conversions::sdk_error(t) => {
                let (valid, item) = read("vec_get", t);
                (valid, wrapped("Ok(", self.debug_value(item)?))
            }
            // VecTryIter forwards T::Error, unlike MapTryIter. Do not
            // mislabel types with a different error representation.
            _ => return Err(format!("unsupported guest Debug collection {:?}", value.ty)),
        };
        // Wide integer TryFromVal promotes a wrong tag to Error. The
        // guest's object accessors cannot return other recoverable errors.
        // MapTryIter normalizes either coordinate to ConversionError.
        let failure = if wide {
            let error = soroban_env_common::Error::from(soroban_env_common::ConversionError);
            text(&format!("Err({error:?})"))
        } else {
            text("Err(ConversionError)")
        };
        let entry = select(valid, success, failure);
        let head = select(
            compare("==", index.get(), num(0)),
            output.get(),
            joined(vec![output.get(), text(", ")]),
        );
        body.extend(output.set(joined(vec![head, entry])));
        body.extend(index.set(calc("+", index.get(), num(1))));
        body.extend(Expr::void().code);
        code.push(Step::While(compare("<", index.get(), end.get()).code, body));
        code.push(Step::Drop);
        Ok(pattern::append(code, joined(vec![output.get(), text(")")])))
    }
}
