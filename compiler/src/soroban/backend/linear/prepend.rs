//! A fresh SDK Bytes built by prepending one byte per bounded iteration
//! need not allocate a host object for every prefix. Borrow the record
//! transfer area only until the suffix is appended to an ordinary Bytes.
//! No borrowed word, address or intermediate object may be observed.
use super::*;
mod strings;

const CAPACITY: u32 = 16;

pub(super) fn operation(c: &Call) -> bool {
    matches!(&c.op, Op::Host(name) if matches!(name.as_str(),
        "bytes_new" | "bytes_len" | "bytes_insert" | "bytes_append"))
}

fn host(c: &Call, name: &str, args: &[Ty], ret: Ty) -> bool {
    matches!(&c.op, Op::Host(id) if id == name) && c.args == args && c.ret == ret
}

// Helper selection is method-wide. Another use of any selected operation
// anywhere in the method would accidentally consume or return a descriptor.
// Raw addresses also observe the module's static layout, even in other methods.
fn outside(code: &[Step], slot: Option<u32>) -> bool {
    code.iter().all(|step| match step {
        Step::Get(i) | Step::Set(i) => Some(*i) != slot,
        Step::Call(c) => {
            !(matches!(&c.op, Op::Host(id) | Op::ExplicitHost(id) if id.contains("linear_memory"))
                || slot.is_some() && operation(c))
        }
        Step::Block(b) | Step::Old(b) => outside(b, slot),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            outside(a, slot) && outside(b, slot)
        }
        _ => true,
    })
}

// Start with an empty expression stack, including in each arm. In particular
// a malformed byte expression cannot consume the pending receiver or index.
// No call here can use transfer space, escape a descriptor or re-enter Wasm.
fn scalar(code: &[Step], locals: &[Ty], len: Option<u32>, expected: Ty) -> bool {
    let mut stack = Vec::<Ty>::new();
    let mut steps = code.iter();
    while let Some(step) = steps.next() {
        let ty = match step {
            Step::Get(i) if Some(*i) == len => {
                if !matches!(steps.next(), Some(Step::Call(c)) if host(c,"bytes_len",&[Ty::Bytes],Ty::U32))
                {
                    return false;
                }
                Ty::U32
            }
            Step::Get(i) if (*i as usize) < locals.len() => locals[*i as usize].clone(),
            Step::Call(c)
                if matches!(
                    c.op,
                    Op::Literal(_) | Op::Arithmetic(_) | Op::IntCast | Op::Representation
                ) && stack.ends_with(&c.args) =>
            {
                stack.truncate(stack.len() - c.args.len());
                c.ret.clone()
            }
            Step::If(a, b)
                if stack.pop() == Some(Ty::Bool)
                    && scalar(a, locals, len, Ty::Bool)
                    && scalar(b, locals, len, Ty::Bool) =>
            {
                Ty::Bool
            }
            Step::Set(i)
                if stack
                    .pop()
                    .is_some_and(|ty| locals.get(*i as usize) == Some(&ty)) =>
            {
                continue
            }
            Step::Drop if stack.pop().is_some() => continue,
            _ => return false,
        };
        if !matches!(ty, Ty::Void | Ty::U8 | Ty::U32 | Ty::I32 | Ty::Bool) {
            return false;
        }
        stack.push(ty);
    }
    stack == [expected]
}

fn iteration(body: &[Step], locals: &[Ty], slot: u32) -> bool {
    let [Step::Get(src), Step::Call(zero), expr @ ..] = body else {
        return false;
    };
    let Some(at) = expr
        .iter()
        .position(|s| matches!(s, Step::Call(c) if operation(c)))
    else {
        return false;
    };
    let ([value @ .., Step::Call(widen)], [Step::Call(insert), Step::Set(dst), rest @ ..]) =
        expr.split_at(at)
    else {
        return false;
    };
    // SDK insert evaluates its operand as u8, then widens to a U32Val.
    // Immediate simplification can prove that widening a representation
    // identity. An arbitrary U32 argument is not a byte.
    *src == slot
        && *dst == slot
        && matches!(&zero.op, Op::Literal(n) if n == "0")
        && zero.args.is_empty()
        && zero.ret == Ty::U32
        && matches!(widen.op, Op::IntCast | Op::Representation)
        && widen.args == [Ty::U8]
        && widen.ret == Ty::U32
        && host(
            insert,
            "bytes_insert",
            &[Ty::Bytes, Ty::U32, Ty::U32],
            Ty::Bytes,
        )
        && scalar(value, locals, None, Ty::U8)
        && scalar(rest, locals, None, Ty::Void)
}

fn consume(code: &[Step], locals: &[Ty], slot: u32) -> bool {
    // String::to_bytes is a single host conversion with no transfer
    // address. Accept it immediately before the append, but no other call.
    let rest = match code {
        [Step::Get(src), Step::Call(convert), Step::Set(dst), Step::Get(prefix), ..]
            if dst == prefix
                && locals.get(*src as usize) == Some(&Ty::String)
                && host(convert, "string_to_bytes", &[Ty::String], Ty::Bytes) =>
        {
            &code[3..]
        }
        _ => code,
    };
    matches!(rest, [Step::Get(prefix), Step::Get(suffix), Step::Call(append), tail @ ..]
        if *prefix != slot && *suffix == slot && locals.get(*prefix as usize) == Some(&Ty::Bytes)
            && host(append, "bytes_append", &[Ty::Bytes, Ty::Bytes], Ty::Bytes)
            && outside(tail, Some(slot)))
}

// Do not introduce a first page into an otherwise page-free byte builder.
// A nonempty literal needs a bulk transfer. A tagged key constructs a
// vector, including when it is built in a directly invoked helper.
fn bulk(defs: &Defs, step: &Step) -> bool {
    match step {
        Step::Call(Call {
            op: Op::Data(bytes),
            ret: Ty::Bytes | Ty::String,
            ..
        }) => !bytes.is_empty(),
        Step::Call(Call {
            op: Op::Storage(name, _),
            ..
        }) => defs.storage.get(name).is_some_and(|s| {
            !s.keys.is_empty() && matches!(s.layout, KeyLayout::Tagged(_) | KeyLayout::Declared)
        }),
        _ => false,
    }
}

fn candidate(p: &Program, m: &Method) -> bool {
    let Some(i) = m.code.iter().position(|s| matches!(s, Step::Bounded(..))) else {
        return false;
    };
    let (
        [prefix @ .., Step::Call(new), Step::Set(slot)],
        [Step::Bounded(test, body, 1..=CAPACITY), Step::Drop, rest @ ..],
    ) = m.code.split_at(i)
    else {
        return false;
    };
    let i = *slot as usize;
    i >= p.defs.functions[&m.name].args.len()
        && m.locals.get(i) == Some(&Ty::Bytes)
        && host(new, "bytes_new", &[], Ty::Bytes)
        && outside(prefix, Some(*slot))
        && scalar(test, &m.locals, Some(*slot), Ty::Bool)
        && iteration(body, &m.locals, *slot)
        && consume(rest, &m.locals, *slot)
        && prefix.iter().any(|s| {
            bulk(&p.defs, s)
                || matches!(s, Step::Invoke(name)
            if p.methods.iter().any(|callee| callee.name == *name
                && callee.code.iter().any(|step| bulk(&p.defs, step))))
        })
}

impl Space {
    pub(in super::super) fn plan_prepend(p: &Program, spaces: &mut [Self]) {
        if !p.methods.iter().all(|m| outside(&m.code, None)) {
            return;
        }
        for (m, space) in p.methods.iter().zip(spaces) {
            space.prepend = !space.enabled && !space.observes_handles && candidate(p, m);
        }
    }
}

impl Body<'_> {
    pub(in super::super) fn prepend_bytes(&mut self, c: &Call) -> Res<()> {
        let name = match &c.op {
            Op::Host(id) => id.as_str(),
            _ => "",
        };
        match name {
            "bytes_new" => {
                let end = self.imports.values(CAPACITY as usize / 8) + CAPACITY as usize;
                self.ops(&[K(end as i64)]);
            }
            "bytes_len" => return self.buffer(c),
            "bytes_insert" => {
                // The unchanged Bounded counter traps before body N+1.
                // Independently reject a full interval or malformed byte
                // *before* computing the first store address.
                self.ops(&[
                    G(0),
                    K(i64::from(CAPACITY) << 32),
                    I::I64GeU,
                    G(2),
                    K(!(255i64 << 32)),
                    I::I64And,
                    K(4),
                    I::I64Ne,
                    I::I32Or,
                ]);
                self.trap_if();
                // At length n the address is end-n, positive until full.
                // Adding 2^32-1 decrements it and increments the length.
                self.ops(&[
                    G(0),
                    K(0xffff_ffff),
                    I::I64Add,
                    I::LocalTee(0),
                    I::I32WrapI64,
                    G(2),
                    K(32),
                    I::I64ShrU,
                    I::I64Store8(w::MemArg { align: 0, ..WORD }),
                    G(0),
                ]);
            }
            "bytes_append" => {
                self.ops(&[
                    G(0),
                    G(1),
                    K(32),
                    I::I64Shl,
                    K(4),
                    I::I64Or,
                    G(1),
                    K(!0xffff_ffff),
                    I::I64And,
                    K(4),
                    I::I64Or,
                ]);
                self.host("bytes_new_from_linear_memory");
                self.host("bytes_append");
            }
            _ => return Err("unexpected private byte suffix adapter".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/internal/prepend.rs"]
mod tests;
