//! A split often builds a two-field private tuple only to unpack it in
//! the success arm. Both operands are already on the stack in source
//! order. Consume them in reverse order, without moving either producer.
use super::*;
use Step::{Get, Set};

fn reads(code: &[Step], uses: &mut [usize]) {
    for step in code {
        match step {
            Get(id) => uses[*id as usize] += 1,
            Step::If(a, b) | Step::Bounded(a, b, _) | Step::While(a, b) => {
                reads(a, uses);
                reads(b, uses);
            }
            Step::Block(body) => reads(body, uses),
            _ => {}
        }
    }
}

fn unwrap(step: &Step, ty: &Ty) -> bool {
    matches!(step,Step::Call(Call{op:Op::Unwrap,args,ret})
        if ret==ty && matches!(args.as_slice(),[Ty::Option(t)] if t.as_ref()==ty))
}

struct Local<'a> {
    space: &'a Space,
    types: &'a [Ty],
    uses: Vec<usize>,
    argc: usize,
}

impl Local<'_> {
    fn temporary(&self, id: u32, ty: &Ty, n: usize) -> bool {
        let i = id as usize;
        i >= self.argc && self.types.get(i) == Some(ty) && self.uses[i] == n
    }

    // A private tuple of two words always has a nonzero length and an
    // aligned pointer. Its descriptor cannot equal the Void sentinel.
    // Requiring the complete constructor rules out optional parameters,
    // failures, unit, externally supplied handles and discriminated pairs.
    fn split(&self, here: &[Step]) -> Option<(usize, [Step; 2])> {
        let [Step::Call(pack), tail @ ..] = here else {
            return None;
        };
        let Ty::Tuple(fields) = &pack.ret else {
            return None;
        };
        if fields.len() != 2
            || fields != &pack.args
            || !private(&pack.ret)
            || !matches!(&pack.op,Op::Pack(keys) if keys.is_empty())
            || !self.space.buffered(pack)
            || !self.space.reserves(pack)
        {
            return None;
        }
        let mut it = tail.iter().peekable();
        let mut carrier = &pack.ret;
        if let Some(Step::Call(wrap)) = it.peek().copied() {
            if wrap.op != Op::Wrap
                || wrap.args != std::slice::from_ref(&pack.ret)
                || !matches!(&wrap.ret,Ty::Option(t) if t.as_ref()==&pack.ret)
            {
                return None;
            }
            carrier = &wrap.ret;
            it.next();
            if it.peek().is_some_and(|s| unwrap(s, &pack.ret)) {
                carrier = &pack.ret;
                it.next();
            }
        }
        let Set(mut slot) = *it.next()? else {
            return None;
        };
        if carrier != &pack.ret && self.temporary(slot, carrier, 1) {
            let (Get(from), take, Set(pair)) = (it.next()?, it.next()?, it.next()?) else {
                return None;
            };
            if *from != slot || !unwrap(take, &pack.ret) {
                return None;
            }
            slot = *pair;
            carrier = &pack.ret;
        }
        if !self.temporary(slot, carrier, 2) {
            return None;
        }
        let mut sinks = [Step::Drop, Step::Drop];
        for (i, ty) in fields.iter().enumerate() {
            if *it.next()? != Get(slot) || (carrier != &pack.ret && !unwrap(it.next()?, &pack.ret))
            {
                return None;
            }
            let Step::Call(field) = it.next()? else {
                return None;
            };
            if !matches!(&field.op,Op::Field(key) if key==if i==0{"0"}else{"1"})
                || field.args != std::slice::from_ref(&pack.ret)
                || field.ret != *ty
                || !self.space.buffered(field)
            {
                return None;
            }
            let sink = it.next()?;
            match sink {
                Set(dst) if self.types.get(*dst as usize) == Some(ty) => {}
                Step::Drop => {}
                _ => return None,
            }
            sinks[1 - i] = sink.clone();
        }
        if matches!(&sinks,[Set(a),Set(b)] if a==b) {
            return None;
        }
        Some((here.len() - it.len(), sinks))
    }

    fn walk(&self, code: &mut Code) {
        let steps = std::mem::take(code);
        let mut it = steps.into_iter();
        while !it.as_slice().is_empty() {
            if let Some((width, sinks)) = self.split(it.as_slice()) {
                it.nth(width - 1);
                code.extend(sinks);
                continue;
            }
            let mut step = it.next().unwrap();
            match &mut step {
                Step::Block(block) => self.walk(block),
                Step::Bounded(a, b, _) | Step::If(a, b) => {
                    self.walk(a);
                    self.walk(b);
                }
                _ => {}
            }
            code.push(step);
        }
    }
}

pub(super) fn simplify(space: &Space, m: &mut Method, argc: usize) {
    if !m
        .locals
        .iter()
        .any(|ty| matches!(ty, Ty::Tuple(_) | Ty::Option(_)) && private(ty))
    {
        return;
    }
    let mut users = vec![0; m.locals.len()];
    reads(&m.code, &mut users);
    Local {
        types: &m.locals,
        uses: users,
        argc,
        space,
    }
    .walk(&mut m.code);
}

#[cfg(test)]
#[path = "../../../../tests/internal/split_pairs.rs"]
mod tests;
