//! Recognize the precise collection formatter on both source and lifted
//! instructions. No user-supplied callback, control flow or storage access
//! is hidden behind an opaque text result.
use super::*;

fn literal(s: &str) -> Expr {
    Expr::call(Op::Data(s.as_bytes().into()), vec![], Ty::Bytes)
        .array_view(Ty::Text(s.len() as u32))
        .array_view(Ty::OwnedText)
}

fn append(a: Expr, b: Expr) -> Expr {
    Expr::call(
        Op::Host("bytes_append".into()),
        vec![a.array_view(Ty::Bytes), b.array_view(Ty::Bytes)],
        Ty::Bytes,
    )
    .array_view(Ty::OwnedText)
}

fn either(mut test: Expr, yes: Expr, no: Expr) -> Expr {
    test.code.push(Step::If(yes.code, no.code));
    Expr {
        ty: yes.ty,
        code: test.code,
    }
}

fn slot(i: u32, ty: &Ty) -> Expr {
    Expr::one(ty.clone(), Step::Get(i))
}

// Only the scalar renderers are summarized. Check the tag test,
// conversion and the saved value's source and type independently.
fn column(word: u32, decoded: u32, ty: &Ty) -> Option<(Expr, Expr)> {
    let how = match ty {
        Ty::Val => Render::Val,
        Ty::I32 | Ty::U32 => Render::Decimal {
            signed: *ty == Ty::I32,
        },
        Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128 => Render::Wide(ty.clone()),
        _ => return None,
    };
    let input = slot(word, &Ty::Val);
    let valid = Expr::call(Op::Accepts(ty.clone()), vec![input.clone()], Ty::Bool);
    let mut code = Expr::call(Op::Convert, vec![input], ty.clone()).code;
    code.push(Step::Set(decoded));
    code.extend(Expr::call(Op::Render(how), vec![slot(decoded, ty)], Ty::OwnedText).code);
    Some((
        valid,
        Expr {
            ty: Ty::OwnedText,
            code,
        },
    ))
}

// The aggregate is captured in source, followed by its bound, cursor,
// output, raw positions and typed success-arm temporaries in that order.
pub(super) fn recognize<'a>(
    m: &Method,
    code: &'a [Step],
    at: usize,
    arity: usize,
) -> Option<FormatLoop<'a>> {
    let step = &code[at];
    let Step::While(test, body) = step else {
        return None;
    };
    let Step::Get(s) = *body.first()? else {
        return None;
    };
    let ty = m.locals.get(s as usize)?;
    let (prefix, length, columns) = match ty {
        Ty::Vec(t) => ("Vec(", "vec_len", vec![("vec_get", &**t)]),
        Ty::Map(k, v) => (
            "Map(",
            "map_len",
            vec![("map_key_by_pos", &**k), ("map_val_by_pos", &**v)],
        ),
        _ => return None,
    };
    let n = columns.len() as u32;
    let last = s.checked_add(3 + 2 * n)?;
    let (bound, cursor, output) = (s + 1, s + 2, s + 3);
    let mut expected = vec![Ty::U32, Ty::U32, Ty::OwnedText];
    expected.extend(vec![Ty::Val; n as usize]);
    expected.extend(columns.iter().map(|(_, ty)| (*ty).clone()));
    if (s as usize) < arity
        || m.locals.get(bound as usize..=last as usize)? != expected
        || !private(&m.code, step, &(s + 4..=last))
    {
        return None;
    }
    let index = || slot(cursor, &Ty::U32);
    let total = || slot(output, &Ty::OwnedText);
    let binary = |name: &str, rhs: Expr, ty: Ty| {
        Expr::call(Op::Arithmetic(name.into()), vec![index(), rhs], ty)
    };
    let mut init = Expr::call(Op::Host(length.into()), vec![slot(s, ty)], Ty::U32).code;
    init.push(Step::Set(bound));
    init.extend(Expr::literal(Ty::U32, 0).code);
    init.push(Step::Set(cursor));
    init.extend(literal(prefix).code);
    init.push(Step::Set(output));
    let before = code[..at].strip_suffix(&init[..])?;
    if before.last() != Some(&Step::Set(s))
        || !code[at + 1..].starts_with(&[Step::Drop, Step::Get(output)])
        || *test != binary("<", slot(bound, &Ty::U32), Ty::Bool).code
    {
        return None;
    }

    let mut expected = vec![];
    for (id, (host, _)) in columns.iter().enumerate() {
        expected.extend(
            Expr::call(
                Op::Host((*host).into()),
                vec![slot(s, ty), index()],
                Ty::Val,
            )
            .code,
        );
        expected.push(Step::Set(s + 4 + id as u32));
    }
    let head = either(
        binary("==", Expr::literal(Ty::U32, 0), Ty::Bool),
        total(),
        append(total(), literal(", ")),
    );
    let (valid, first) = column(s + 4, s + 4 + n, columns[0].1)?;
    let (valid, ok) = if n == 2 {
        let (other, second) = column(s + 5, s + 7, columns[1].1)?;
        let pair = append(append(literal("Ok(("), first), literal(", "));
        (
            either(valid, other, Expr::literal(Ty::Bool, 0)),
            append(append(pair, second), literal("))")),
        )
    } else {
        (valid, append(append(literal("Ok("), first), literal(")")))
    };
    let failure = match ty {
        Ty::Vec(t) if matches!(**t, Ty::U64 | Ty::I64 | Ty::U128 | Ty::I128) => {
            literal("Err(Error(Value, UnexpectedType))")
        }
        _ => literal("Err(ConversionError)"),
    };
    expected.extend(append(head, either(valid, ok, failure)).code);
    expected.push(Step::Set(output));
    expected.extend(binary("+", Expr::literal(Ty::U32, 1), Ty::U32).code);
    expected.push(Step::Set(cursor));
    expected.extend(Expr::void().code);
    (*body == expected).then_some(FormatLoop {
        step,
        init: &code[at - init.len()..at],
        test,
        body,
        source: s,
        bound,
        cursor,
        output,
    })
}

// Private scratch can differ on an empty iteration or when the last
// element failed conversion. No expression outside this loop may see it.
fn private(code: &[Step], here: &Step, scratch: &std::ops::RangeInclusive<u32>) -> bool {
    code.iter().all(|step| {
        std::ptr::eq(step, here)
            || match step {
                Step::Set(i) | Step::Get(i) => !scratch.contains(i),
                Step::Block(body) | Step::Old(body) => private(body, here, scratch),
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    private(a, here, scratch) && private(b, here, scratch)
                }
                _ => true,
            }
    })
}
