//! Track an upper bound on the number of words in every intermediate
//! buffer. Keep the ordinary host representation for unknown extents,
//! cyclic control flow, external values and mixed host operations.
use super::*;

// A zero-length row still has a descriptor. Its declared width cannot
// be used to distinguish a movable word from a nested allocation.
fn scalar(t: &Ty) -> bool {
    match t {
        Ty::NonZero(t) | Ty::Wrapping(t) | Ty::Saturating(t) | Ty::Option(t) => scalar(t),
        t if t.parse_tag() => true,
        Ty::Bool
        | Ty::Void
        | Ty::Char
        | Ty::Surrogate
        | Ty::Ordering
        | Ty::DisjointError
        | Ty::ConversionError(_)
        | Ty::U8
        | Ty::I8
        | Ty::U16
        | Ty::I16
        | Ty::U32
        | Ty::I32 => true,
        _ => false,
    }
}

fn words(t: &Ty) -> Option<usize> {
    match t {
        t if scalar(t) => Some(0),
        // An owned collection's length comes from its reaching stores.
        // Only a complete word may be moved without relocating a second
        // allocation or inspecting an SDK object.
        Ty::HeapVec(t) | Ty::HeapDeque(t) | Ty::HeapList(t) | Ty::BinaryHeap(t) if scalar(t) => {
            Some(u32::MAX as usize)
        }
        // A nonempty fixed byte row has a known extent when read back.
        // The outer buffer holds immutable descriptors. Neither the rows
        // nor their containing vector can enter a public argument/result.
        Ty::HeapVec(t) if matches!(&**t, Ty::Array(b, 1..=8192) if **b == Ty::U8) => {
            Some(u32::MAX as usize)
        }
        Ty::OwnedText => Some(u32::MAX as usize),
        Ty::Text(n) => Some(*n as usize),
        Ty::Utf8Chunk(_) | Ty::Utf8Error => Some(2),
        Ty::Array(elem, n) | Ty::Slice(elem, n) => words(elem).map(|_| *n as usize),
        Ty::Tuple(items) if items.iter().all(|t| words(t).is_some()) => Some(items.len()),
        Ty::Option(t) => words(t),
        Ty::LocalOption(t) => words(t).map(|_| 2),
        Ty::LocalResult(a, b) if matches!((&**a, &**b), (Ty::Void, Ty::OpaqueError)) => Some(2),
        Ty::LocalResult(a, b) => words(a).and_then(|_| words(b)).map(|_| 2),
        _ => None,
    }
}

// arrays::put retypes vec_put's fresh snapshot immediately. A read-only
// vector, an SDK Vec update or a nested element is not a reason to switch
// representations. The eligibility checks for the whole method still apply.
fn array_write(c: &Call, next: Option<&Step>) -> bool {
    matches!((&c.op, &c.ret, next),
        (Op::Host(name), Ty::Vec(t), Some(Step::Call(Call {
            op: Op::Representation, ret: Ty::Array(elem, _), ..
        }))) if name == "vec_put" && elem == t && scalar(t))
}

// Bytes::from_slice(&e, &row) on a fixed [u8; N] goes through a
// BytesN<N> backing view. Only that exact local tail may consume a
// descriptor. A real BytesN input, SDK conversion or intermediate call
// must keep using the normal object adapters.
fn terminal_bytes(code: &Code) -> Option<Call> {
    let (Step::Call(c), before) = code.split_last()? else {
        return None;
    };
    match (&c.op, c.args.as_slice(), &c.ret) {
        _ if terminal::view(c) && !terminal::nested(before, c) => Some(c.clone()),
        (Op::Convert, [Ty::BytesN(n)], Ty::Bytes)
            if matches!(before.last(), Some(Step::Call(view))
            if view.op == Op::Representation && view.ret == Ty::BytesN(*n)
                && matches!(view.args.as_slice(), [Ty::Array(t, width)] if **t == Ty::U8 && width == n)) =>
        {
            Some(c.clone())
        }
        _ => None,
    }
}

// A direct call need not evict all the caller's buffers. Permit a
// private leaf operating exclusively on single-word values, with no
// host calls, nested calls or scratch allocations of its own.
fn scalar_leaf(code: &Code) -> bool {
    code.iter().all(|step| match step {
        Step::Call(c) => {
            matches!(
                c.op,
                Op::Literal(_)
                    | Op::Check
                    | Op::IntCast
                    | Op::Representation
                    | Op::Convert
                    | Op::CarryProduct(_)
                    | Op::CarrySum { .. }
                    | Op::Bits(
                        BitOp::Ascii(_)
                            | BitOp::UnicodeWidth
                            | BitOp::EscapeAt
                            | BitOp::Rotate { .. }
                    )
                    | Op::Arithmetic(_)
                    | Op::Assert
            ) && scalar(&c.ret)
                && c.args.iter().all(scalar)
        }
        Step::Block(inner) => scalar_leaf(inner),
        Step::If(a, b) | Step::Bounded(a, b, _) => scalar_leaf(a) && scalar_leaf(b),
        Step::Get(_) | Step::Set(_) | Step::Leave(_) | Step::Drop | Step::Return => true,
        _ => false,
    })
}

struct Bounds<'a> {
    program: &'a Program,
    trees: bool,
    space: Space,
    exits: Vec<usize>,
    worthwhile: bool,
    fixed_write: bool,
    local_read: bool,
    growing: bool,
    regular: bool,
    small_expansion: bool,
    byte_edit: bool,
    stored: Vec<usize>,
    saw_output: bool,
}

impl Bounds<'_> {
    fn fixed_output(&self) -> bool {
        matches!(&self.space.output, Some(c) if c.op == Op::Convert || matches!(c.ret,Ty::BytesN(_)))
    }

    fn size(&mut self, c: &Call, args: &[usize]) -> Option<usize> {
        // SDK objects on the operand stack are private backing stores.
        // A final byte or vector view can be copied to a real SDK object.
        // A repeated signature disqualifies the method unless the
        // constructor is selected by its unique position at the exit.
        if self.space.output.as_ref() == Some(c) && !terminal::view(c) {
            if self.saw_output {
                return None;
            }
            self.saw_output = true;
            if matches!(c.ret, Ty::Vec(_) | Ty::Tuple(_)) && !terminal::tuple(c) {
                return Some(0);
            }
            if let [Ty::BytesN(n)] = c.args.as_slice() {
                return (args[0] == *n as usize).then_some(args[0]);
            }
        }
        let typed = || words(&c.ret);
        let n = match &c.op {
            Op::Data(bytes) if matches!(c.ret, Ty::Bytes | Ty::BytesN(_)) => {
                // A data segment is compact. Avoid turning more than one
                // arrays::pack_bytes chunk into one Wasm store per byte
                // just to service a final fixed view.
                if bytes.len() > 24 && self.fixed_output() {
                    return None;
                }
                bytes.len()
            }
            Op::Tally(_) => {
                self.worthwhile = true;
                0
            }
            Op::Host(id) => match id.as_str() {
                name if self.trees && name.starts_with("map_") => {
                    self.growing = true;
                    ordered::size(name, c, args)?
                }
                "vec_slice" | "bytes_slice" => {
                    self.worthwhile = true;
                    args[0]
                }
                "vec_get" | "bytes_get" => {
                    // The whole method must first pass the closed buffer
                    // check. A local scalar array then needs neither an
                    // SDK allocation nor an imported getter on each read.
                    self.local_read |= id == "vec_get"
                        && !self.space.offsets.is_empty()
                        && matches!(&c.args[0], Ty::Array(t, _) | Ty::Vec(t) if scalar(t));
                    typed()?
                }
                "vec_new" | "bytes_new" | "bytes_len" | "vec_len" => 0,
                "bytes_put" | "vec_put" => args[0],
                "bytes_push" | "vec_push_back" | "bytes_insert" | "vec_insert" => {
                    args[0].checked_add(1)?
                }
                // An empty deletion traps before writing either run.
                "bytes_del" | "vec_del" | "bytes_pop" | "vec_pop_back" | "vec_pop_front" => {
                    args[0].saturating_sub(1)
                }
                "bytes_append" | "vec_append" => args[0].checked_add(args[1])?,
                _ => return None,
            },
            // Character, numeric and error newtypes carry a single
            // word. Reinterpreting that word creates no new owner.
            Op::Representation if scalar(&c.args[0]) && scalar(&c.ret) => 0,
            Op::Representation if self.trees && ordered::view(c) => args[0],
            Op::FreshVector | Op::FreshBytes => args[0],
            Op::Representation if private(&c.args[0]) && private(&c.ret) => {
                self.growing |= matches!(
                    c.ret,
                    Ty::HeapVec(_) | Ty::HeapDeque(_) | Ty::HeapList(_) | Ty::BinaryHeap(_)
                );
                if matches!(&c.ret,Ty::Array(t,_) if **t==Ty::U8) || matches!(&c.ret, Ty::Slice(..))
                {
                    self.worthwhile = true;
                }
                // A typed projection has its own (often smaller)
                // capacity. A raw view retains the source extent.
                match &c.ret {
                    Ty::Bytes | Ty::BytesN(_) | Ty::Vec(_) => args[0],
                    t => words(t)?.min(args[0]),
                }
            }
            // One fresh interval suffices. The host copies each byte
            // sequence synchronously before we materialize the next.
            Op::Pack(_) if terminal::tuple(c) && self.space.output.as_ref() == Some(c) => {
                args.iter().max()?.div_ceil(8)
            }
            Op::Pack(fields) if fields.is_empty() => {
                // Keep checked conversion payloads and private arrays of
                // disjoint projections in this method's local storage.
                // A parser reading a local buffer can keep both the
                // input and its (success, value or error code) pair here.
                if matches!(&c.ret,Ty::LocalResult(_,e) if matches!(**e, Ty::DisjointError | Ty::ConversionError(_))
                    || (e.parse_tag() && !self.space.offsets.is_empty()))
                {
                    self.worthwhile = true;
                }
                if !matches!(c.ret, Ty::Vec(_) | Ty::Bytes) {
                    typed()?;
                }
                args.len()
            }
            Op::Field(key) if key.parse::<usize>().is_ok() => typed()?,
            Op::Wrap | Op::IsSome | Op::Unwrap | Op::Or | Op::Literal(_) => typed()?,
            Op::Bits(BitOp::EncodeLe) if matches!(c.args[0].integer(), Some((8 | 16 | 32, _))) => {
                self.worthwhile = true;
                c.args[0].integer().unwrap().0 as usize / 8
            }
            Op::Bits(BitOp::DecodeLe) if matches!(c.ret.integer(), Some((8 | 16 | 32, _))) => {
                self.worthwhile = true;
                0
            }
            Op::Check
            | Op::Assert
            | Op::Guard(..)
            | Op::IntCast
            | Op::Convert
            | Op::Unicode(_)
            | Op::Bits(_)
            | Op::CarryProduct(_)
            | Op::CarrySum { .. }
            | Op::Arithmetic(_)
            | Op::Optional(Optional::Arithmetic(_) | Optional::Narrow(_))
                if !private(&c.ret) && !c.args.iter().any(private) =>
            {
                typed()?
            }
            _ => return None,
        };
        if self.space.reserves(c) {
            self.byte_edit |= matches!(&c.op, Op::Host(name) if name.starts_with("bytes_"));
            let start = self.space.bytes;
            self.space.bytes = start.checked_add(n.checked_mul(8)?)?;
            if self.space.bytes > 65536 {
                return None;
            }
            self.space.offsets.push_back((start, n));
        }
        Some(n)
    }
    fn block(&mut self, locals: &[Ty], code: &Code) -> Option<usize> {
        let mut stack: Vec<usize> = vec![];
        for (at, step) in code.iter().enumerate() {
            let n = match step {
                Step::Get(i) => {
                    let ty = locals.get(*i as usize)?;
                    let declared = if self.trees && ordered::tree(ty) {
                        u32::MAX as usize
                    } else {
                        words(ty)?
                    };
                    if declared == u32::MAX as usize {
                        self.stored[*i as usize]
                    } else {
                        declared
                    }
                }
                // Keep the maximum observed assignment over every path.
                // Back edges are rejected or unrolled before planning,
                // so no later assignment can reach an earlier read.
                Step::Set(i) => {
                    let bound = self.stored.get_mut(*i as usize)?;
                    *bound = (*bound).max(stack.pop()?);
                    continue;
                }
                Step::Drop => {
                    stack.pop()?;
                    continue;
                }
                Step::Invoke(name) => {
                    let sig = &self.program.defs.functions[name];
                    if sig.public || !scalar(&sig.ret) || sig.args.iter().any(|(_, t)| !scalar(t)) {
                        return None;
                    }
                    let callee = self.program.methods.iter().find(|m| &m.name == name)?;
                    if !scalar_leaf(&callee.code) {
                        return None;
                    }
                    stack.truncate(stack.len().checked_sub(sig.args.len())?);
                    0
                }
                Step::Call(c) => {
                    if self.trees && !ordered::closed(c, &code[at + 1..]) {
                        return None;
                    }
                    self.fixed_write |= array_write(c, code.get(at + 1));
                    let start = stack.len().checked_sub(c.args.len())?;
                    let n = self.size(c, &stack[start..])?;
                    stack.truncate(start);
                    n
                }
                Step::Bounded(test, body, limit) => {
                    let at = self.space.offsets.len();
                    let result = self.block(locals, &unroll(test, body, *limit))?;
                    if self.growing && *limit >= 2 {
                        self.space.pad_growth(at, test, body);
                    }
                    if self.space.window(at, test, body, *limit).is_none() {
                        self.regular = false;
                        self.small_expansion &= *limit <= 4;
                    }
                    result
                }
                Step::Block(inner) => {
                    self.exits.push(0);
                    self.block(locals, inner)?.max(self.exits.pop().unwrap())
                }
                Step::If(a, b) => {
                    stack.pop()?;
                    self.block(locals, a)?.max(self.block(locals, b)?)
                }
                Step::Leave(depth) => {
                    let target = self.exits.iter_mut().rev().nth(*depth as usize)?;
                    *target = (*target).max(*stack.last()?);
                    continue;
                }
                Step::Return if self.space.output.is_none() => continue,
                _ => return None,
            };
            stack.push(n);
        }
        stack.pop()
    }
}

impl Space {
    pub(in super::super) fn plan(program: &Program, m: &Method) -> Self {
        Self::with_pair(program, m, None)
    }

    pub(super) fn isolated(program: &Program, m: &Method) -> Self {
        let sig = &program.defs.functions[&m.name];
        if let Some(pair) = tuples::candidate(sig, m) {
            let proposed = Self::with_pair(program, m, Some(pair));
            if proposed.enabled {
                return proposed;
            }
            // The extra branch snapshots need space in the same bounded
            // arena. Retry the ordinary layout if they would overflow it.
        }
        Self::plan(program, m)
    }

    fn with_pair(program: &Program, m: &Method, pair: Option<Ty>) -> Self {
        let sig = &program.defs.functions[&m.name];
        let output = if sig.public && matches!(sig.ret, Ty::Bytes | Ty::BytesN(_)) {
            terminal_bytes(&m.code).filter(|c| c.ret == sig.ret)
        } else {
            match m.code.last() {
                Some(Step::Call(c)) if sig.public && sig.ret == c.ret && terminal::tuple(c) => {
                    Some(c.clone())
                }
                _ => output::vector(m, sig)
                    .map(|v| v.result.clone())
                    .or_else(|| output::pair(m, sig).cloned()),
            }
        };
        let trees = sig.public
            && m.locals.iter().any(ordered::tree)
            && sig.args.iter().all(|(_, t)| scalar(t));
        if output.is_none() && (private(&sig.ret) || words(&sig.ret).is_none())
            || m.locals
                .iter()
                .any(|t| !(trees && ordered::tree(t)) && words(t).is_none())
        {
            return Self::default();
        }
        let mut plan = Bounds {
            program,
            trees,
            space: Space {
                enabled: true,
                output,
                pair,
                ..Space::default()
            },
            exits: Vec::new(),
            worthwhile: false,
            fixed_write: false,
            local_read: false,
            growing: false,
            regular: true,
            small_expansion: true,
            byte_edit: false,
            stored: vec![0; m.locals.len()],
            saw_output: false,
        };
        for (index, (_, t)) in sig.args.iter().enumerate().filter(|(_, (_, t))| private(t)) {
            // In a private call all the elements have already gone
            // through their typed constructors. Bytes use a different
            // wire representation. An inner buffer cannot be relocated
            // by copying its outer handle.
            let Ty::Array(elem, n) = t else {
                return Self::default();
            };
            if sig.public
                || **elem == Ty::U8
                || !scalar(elem)
                || *n == 0
                || *n as usize > (65536 - plan.space.bytes) / 8
            {
                return Self::default();
            }
            plan.space.inputs.push(index as u32);
            plan.space
                .offsets
                .push_back((plan.space.bytes, *n as usize));
            plan.space.bytes += *n as usize * 8;
        }
        if !sig.public {
            if plan.space.inputs.is_empty() || counters(&m.code) == 0 {
                return Self::default();
            }
            plan.worthwhile = true;
        }
        if plan.block(&m.locals, &m.code).is_none() {
            return Self::default();
        }
        // Select fixed-array writes only if all allocating loops can
        // share their instructions without sharing their storage slots.
        let useful = if plan.fixed_output()
            || plan.space.output.as_ref().is_some_and(|c| {
                matches!(c.args.first(), Some(Ty::HeapVec(_))) || terminal::tuple(c)
            }) {
            // Returning an unchanged literal already costs one SDK call.
            plan.byte_edit && plan.regular
        } else {
            // Tiny nested loops can also edit an auxiliary buffer alongside
            // the fixed row. Retain the original unrolled disjoint slots
            // when there are at most four trips and 128 words in total.
            plan.worthwhile
                || plan.regular
                    && (plan.fixed_write
                        || plan.growing
                        || plan.local_read && !fixed::handles_reads(program, m))
                || plan.small_expansion
                    && plan.fixed_write
                    && plan.growing
                    && plan.space.bytes <= 1024
        };
        if useful {
            plan.space.snapshots = fixed::snapshots(m);
            plan.space
        } else {
            Self::default()
        }
    }
}
