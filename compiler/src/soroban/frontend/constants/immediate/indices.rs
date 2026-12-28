//! A saved endpoint often has only one reader after its bounds assertion
//! has folded. Move the original literal to that use. The ordinary
//! forwarding pass removes the now unread assignment.
use super::*;

fn reads(code: &[Step], counts: &mut [usize]) {
    for step in code {
        match step {
            Step::Get(i) => counts[*i as usize] += 1,
            Step::If(a, b) | Step::Bounded(a, b, _) => {
                reads(a, counts);
                reads(b, counts);
            }
            Step::Block(inner) => reads(inner, counts),
            _ => {}
        }
    }
}

fn endpoint(rest: &[Step]) -> bool {
    // Either the last argument, or the start of a slice whose end
    // is a plain read or literal. Never bypass the slice or access.
    let (call, start) = match rest {
        [Step::Call(c), ..] if matches!(c.op, Op::Host(_)) => (c, false),
        [Step::Get(_)
        | Step::Call(Call {
            op: Op::Literal(_), ..
        }), Step::Call(c), ..] => (c, true),
        _ => return false,
    };
    let Op::Host(name) = &call.op else {
        return false;
    };
    match (name.as_str(), call.args.as_slice(), &call.ret) {
        ("bytes_get", [Ty::Bytes | Ty::BytesN(_), Ty::U32], Ty::U32) => !start,
        ("vec_get", [Ty::Vec(t), Ty::U32], out) => !start && t.as_ref() == out,
        ("bytes_slice", [Ty::Bytes | Ty::BytesN(_), Ty::U32, Ty::U32], Ty::Bytes) => true,
        ("vec_slice", [Ty::Vec(a), Ty::U32, Ty::U32], Ty::Vec(b)) => a == b,
        _ => false,
    }
}

fn relocate(facts: &Facts<'_>, code: &mut [Step], argc: usize, counts: &[usize]) {
    // Each branch and each half of a loop has a fresh map. Thus the
    // literal dominates its read in the very same execution of this
    // block, including if the backend later unrolls the loop.
    let mut saved = BTreeMap::new();
    for at in 0..code.len() {
        match &code[at] {
            Step::Set(i) => {
                let slot = *i as usize;
                if slot >= argc
                    && facts.writes[slot] == 1
                    && counts[slot] == 1
                    && facts.types[slot] == Ty::U32
                    && matches!(code[..at].last(), Some(Step::Call(c)) if c.ret == Ty::U32 && literal(c).is_some())
                {
                    saved.insert(*i, at - 1);
                }
            }
            Step::Get(i) => {
                if let Some(&origin) = saved.get(i) {
                    if endpoint(&code[at + 1..]) {
                        code[at] = code[origin].clone();
                    }
                }
            }
            _ => {}
        }
        match &mut code[at] {
            Step::If(a, b) | Step::Bounded(a, b, _) => {
                relocate(facts, a, argc, counts);
                relocate(facts, b, argc, counts);
            }
            Step::Block(inner) => relocate(facts, inner, argc, counts),
            _ => {}
        }
    }
}

pub(super) fn forward(facts: &Facts<'_>, code: &mut [Step], argc: usize) {
    let mut counts = vec![0; facts.types.len()];
    reads(code, &mut counts);
    relocate(facts, code, argc, &counts);
}
