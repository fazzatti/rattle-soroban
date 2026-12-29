//! Share only the discriminant of the fresh, unnamed scrutinee snapshot.
//! IsSome is a wire sentinel comparison. A local pair's field zero is
//! a checked immediate Bool, so reading it cannot issue a relative object
//! handle. A nested payload read can issue one even for an object that
//! was just read. Retain every such read in its original order and arm.
use super::*;

struct Arm<'a> {
    positive: bool,
    suffix: Option<&'a Code>,
    body: &'a Code,
}

fn chain(arms: &[Arm<'_>], failure: &[Step]) -> Code {
    let mut rest = failure.to_vec();
    for arm in arms.iter().rev() {
        rest = match arm.suffix {
            None => arm.body.clone(),
            Some(suffix) => {
                let mut test = suffix.clone();
                test.push(Step::If(arm.body.clone(), rest));
                test
            }
        };
    }
    rest
}

pub(super) fn root(value: &Expr, count: usize, result: &Expr) -> Option<Code> {
    if !matches!(value.code.as_slice(), [Step::Get(_)]) || outcomes::parts(&value.ty).is_none() {
        return None;
    }
    let present = outcomes::present(value);
    let missing = Expr::call(
        Op::Arithmetic("==".into()),
        vec![present.clone(), flag(false)],
        Ty::Bool,
    );
    let miss = flag(false);
    let mut arms = Vec::with_capacity(count);
    let mut tail = &result.code;
    for _ in 0..count {
        let [test @ .., Step::If(body, rest)] = tail.as_slice() else {
            return None;
        };
        // A nested pattern is exactly then(discriminant, suffix).
        let (root, suffix) = match test {
            [root @ .., Step::If(check, no)] if *no == miss.code => (root, Some(check)),
            _ => (test, None),
        };
        let positive = root == present.code.as_slice();
        if !positive && root != missing.code.as_slice() {
            return None;
        }
        arms.push(Arm {
            positive,
            suffix,
            body,
        });
        tail = rest;
    }
    // An inserted arm coercion or another fallback can be observable.
    // Duplicate only the synthetic unreachable assertion, never user code.
    if *tail != Expr::call(Op::Assert, vec![miss], result.ty.clone()).code {
        return None;
    }
    let first = arms.first()?.positive;
    let split = arms.iter().position(|arm| arm.positive != first)?;
    let (left, right) = arms.split_at(split);
    if right.iter().any(|arm| arm.positive == first) {
        return None;
    }
    // Keep the first constructor first, including when it is Err or None.
    let mut code = if first { present.code } else { missing.code };
    code.push(Step::If(chain(left, tail), chain(right, tail)));
    Some(code)
}

#[cfg(test)]
#[path = "../../../../tests/internal/root_dispatch.rs"]
mod tests;
