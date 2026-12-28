//! Iteration is over bytes. A non-ASCII byte never changes case and
//! vertical tab is not ASCII whitespace in Rust.
use super::*;
use iterators::Local;

fn capacity(base: &Expr) -> Res<Option<u32>> {
    let (t, n) = base.ty.sequence().unwrap();
    if *t != Ty::U8 {
        return Err("use a u8 slice for ASCII operations".into());
    }
    Ok((n <= 64).then_some(n))
}

fn scan(code: &mut Code, limit: Option<u32>, test: Expr, mut step: Code) -> Res<()> {
    step.extend(Expr::void().code);
    code.extend(expr::bounded(test.code, step, limit)?);
    code.push(Step::Drop);
    Ok(())
}

impl Scope<'_> {
    pub(in super::super) fn change_case(
        &mut self,
        base: &Expr,
        slot: u32,
        m: &syn::ExprMethodCall,
        code: &mut Code,
    ) -> Res<Expr> {
        let bound = expr::loop_bound(&m.attrs)?.or(capacity(base)?);
        let pos = Local::new(self, num(0), code);
        let size = self.save(len(base), code);
        let op = m.method.to_string().replacen("make_", "to_", 1);
        let val = self.method(item(base.clone(), pos.get()), &op, vec![], None)?;
        let mut step = vec![];
        assign(&mut step, slot, arrays::put(base.clone(), pos.get(), val));
        step.extend(pos.set(calc("+", pos.get(), num(1))));
        scan(code, bound, compare("<", pos.get(), size), step)?;
        Ok(base.clone())
    }

    pub(in super::super) fn ascii_slice(
        &mut self,
        base: &Expr,
        op: &str,
        args: &[&E],
        code: &mut Code,
    ) -> Res<Expr> {
        let bound = capacity(base)?;
        let start = Local::new(self, num(0), code);
        let end = Local::new(self, len(base), code);
        let more = || compare("<", start.get(), end.get());
        let forward = || start.set(calc("+", start.get(), num(1)));
        let first = || item(base.clone(), start.get());
        if op.starts_with("trim_") {
            if op != "trim_ascii_end" {
                let blank = self.method(first(), "is_ascii_whitespace", vec![], None)?;
                scan(code, bound, select(more(), blank, flag(false)), forward())?;
            }
            if op != "trim_ascii_start" {
                let last = calc("-", end.get(), num(1));
                let byte = item(base.clone(), last.clone());
                let blank = self.method(byte, "is_ascii_whitespace", vec![], None)?;
                let test = select(more(), blank, flag(false));
                scan(code, bound, test, end.set(last))?;
            }
            return Ok(segment(base, start.get(), end.get()));
        }
        let (same, test) = if let [other] = args {
            let source = self.sequence_arg(base, other, code)?;
            let same = self.save(compare("==", end.get(), len(&source)), code);
            let equal = numbers::ascii::equal_ignore_case(first(), item(source, start.get()));
            (same, equal)
        } else {
            (flag(true), self.method(first(), "is_ascii", vec![], None)?)
        };
        let ok = select(more(), test, flag(false));
        let test = select(same.clone(), ok, flag(false));
        scan(code, bound, test, forward())?;
        Ok(select(
            same,
            compare("==", start.get(), end.get()),
            flag(false),
        ))
    }
}
