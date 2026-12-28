//! Direct Soroban Wasm emission. Methods are a small structured instruction
//! language over typed helper calls. Compact physical adapters share code,
//! while replay checks the exact encoding and the logical type at each site.
mod adapters;
mod arithmetic_tuple;
mod bits;
mod compact;
mod contract_errors;
mod division;
mod empty;
mod endian;
mod exits;
mod format;
mod headroom;
mod inline;
mod integers;
mod key_cache;
mod lift;
mod linear;
mod locals;
mod methods;
mod moves;
mod page;
mod page_views;
mod products;
mod records;
mod sentinels;
mod symbols;
mod tagged;
mod trim;
mod unicode;
mod val;
mod words;
mod xdr;

use super::*;
use compact::Binding;
pub(super) use linear::forward_rows;
use moves::{Fold, Reads};
use wasm_encoder::{self as w, BlockType as Block, Instruction as I, ValType::I64};

#[derive(Default)]
struct Pool {
    shared_codec: bool,
    hosts: Vec<&'static str>,
    data: Vec<u8>,
    scratch: std::ops::Range<usize>,
    offsets: BTreeMap<Vec<u8>, usize>,
}

struct Body<'a> {
    imports: &'a mut Pool,
    layout: &'a mut Layout,
    defs: &'a Defs,
    code: Adapter,
    next: u32,
    optional: bool,
    probe: bool,
    // A read-only SDK authorization decode can retain the args vector
    // until all fields have been checked, before any re-encoding.
    capture: Option<u32>,
    // Only active while compiling a closed tuple of primitive operations.
    shared_limbs: Option<[[u32; 2]; 2]>,
}

// Host indices are stable as we collect imports. Calls between adapters
// are relative to the end of that import table until its size is known.
#[derive(Default)]
struct Adapter {
    locals: u32,
    ops: Vec<I<'static>>,
    checks: Vec<(usize, u32)>,
    // The first byte after all shared tables and private method buffers
    // is known only after the last helper has registered its static data.
    dynamic: Vec<usize>,
}

impl Adapter {
    fn resolved(&self, layout: &Layout, dynamic: usize) -> Vec<I<'static>> {
        let mut ops = Vec::with_capacity(self.ops.len());
        let mut calls = self.checks.iter().peekable();
        let mut addresses = self.dynamic.iter().peekable();
        for (i, op) in self.ops.iter().enumerate() {
            if let Some(&(_, index)) = calls.next_if(|(pos, _)| *pos == i) {
                ops.extend(layout.expand(layout.bindings[index as usize]));
            } else if addresses.next_if(|pos| **pos == i).is_some() {
                ops.push(I::I64Const(dynamic as i64));
            } else {
                ops.push(op.clone());
            }
        }
        ops
    }

    fn finish(&self, layout: &Layout, dynamic: usize) -> w::Function {
        let mut f = w::Function::new_with_locals_types(vec![I64; self.locals as usize]);
        let mut ops = self.resolved(layout, dynamic).into_iter().peekable();
        while let Some(op) = ops.next() {
            let op = match op {
                I::LocalSet(id)
                    if ops
                        .next_if(|next| matches!(next, I::LocalGet(n) if *n == id))
                        .is_some() =>
                {
                    I::LocalTee(id)
                }
                other => other,
            };
            f.instruction(&op);
        }
        f.instruction(&I::End);
        f
    }
}

impl<'a> Body<'a> {
    fn new(imports: &'a mut Pool, layout: &'a mut Layout, defs: &'a Defs, argc: u32) -> Self {
        Self {
            imports,
            layout,
            defs,
            code: Adapter::default(),
            next: argc,
            probe: false,
            capture: None,
            shared_limbs: None,
            optional: false,
        }
    }

    fn finish(mut self, argc: u32) -> Adapter {
        self.code.locals = self.next - argc;
        self.code.trim(argc as usize);
        self.code
    }

    fn ops(&mut self, ops: &[I<'static>]) {
        self.code.ops.extend_from_slice(ops)
    }
    fn temp(&mut self) -> u32 {
        self.next += 1;
        self.next - 1
    }
    fn host(&mut self, name: &str) {
        let pool = &mut self.imports.hosts;
        let id = pool.iter().position(|h| *h == name).unwrap_or_else(|| {
            pool.push(host::get(name).unwrap().0);
            pool.len() - 1
        });
        self.ops(&[I::Call(id as u32)]);
    }
    fn trap_if(&mut self) {
        self.ops(&[I::If(Block::Empty)]);
        if self.probe {
            self.ops(&[I::I64Const(0), I::Return]);
        } else if self.optional {
            self.ops(&[I::I64Const(2), I::Return]);
        } else {
            self.ops(&[I::Unreachable]);
        }
        self.ops(&[I::End]);
    }
    fn check_member(&mut self, ty: &Ty) {
        // Only the fixed, nonrecursive SDK auth schemas enter this path.
        // Keep captured fields in locals even across nested map unpacks,
        // which share the host transfer buffer.
        if let Some(slot) = self.capture {
            if matches!(ty, Ty::Vec(t) if **t == Ty::Val) {
                self.ops(&[I::LocalTee(slot)]);
            }
            if matches!(ty, Ty::Named(name) if self.defs.origins.sdk_type(name)) {
                let nested = self.temp();
                self.ops(&[I::LocalSet(nested)]);
                self.check(nested, ty);
                self.ops(&[I::LocalGet(nested)]);
                return;
            }
        }
        // Each shape is emitted once, including recursive optional fields.
        if self.probe {
            self.helper(&Call {
                op: Op::Accepts(ty.clone()),
                args: vec![Ty::Val],
                ret: Ty::Bool,
            });
            self.ops(&[I::I64Eqz]);
            self.trap_if();
            return;
        }
        let check = Call {
            op: Op::Check,
            args: vec![ty.clone()],
            ret: ty.clone(),
        };
        self.helper(&check);
    }

    fn helper(&mut self, call: &Call) {
        self.invoke(Helper::Typed(call.clone()));
    }

    fn invoke(&mut self, helper: Helper) {
        let id = self.layout.intern(helper);
        self.code.checks.push((self.code.ops.len(), id));
        self.ops(&[I::Call(id)]);
    }
}

/// Only typed calls are reachable from contract methods. Bit-level ABI
/// helpers live inside canonical adapters and never appear in proof IR.
#[derive(Clone, PartialEq)]
enum Helper {
    Typed(Call),
    Buffer(Call),
    // The first argument already carries the canonical tagged vector.
    Keyed(Call),
    Endian(Box<endian::Pair>),
    ArithmeticTuple(Box<arithmetic_tuple::Tuple>),
    Headroom(Box<headroom::Check>),
    Window(Box<linear::writebacks::Writeback>),
    Word(Ty, usize),
    Pack(Ty),
    Div128(Ty),
    MulHigh,
    Vector(usize),
    ArrayInput,
    Page,
}

impl Helper {
    fn argc(&self) -> usize {
        match self {
            Self::Typed(c) | Self::Keyed(c) => c.args.len(),
            Self::Buffer(c) => c.args.len() + usize::from(linear::allocates(c)),
            Self::Endian(pair) => 1 + usize::from(pair.writes()),
            Self::Window(_) => 5,
            Self::Word(..) => 1,
            Self::Div128(_) => 3,
            Self::Vector(n) => *n,
            Self::ArrayInput | Self::MulHigh => 2,
            Self::Page => 0,
            Self::ArithmeticTuple(tuple) => 2 + usize::from(tuple.distance().is_some()),
            Self::Headroom(_) => 2,
            Self::Pack(ty) => (ty.integer().unwrap().0 / 64) as usize,
        }
    }
}

// The counter locals belong to the backend and cannot be read or
// assigned by source code. Siblings reuse the same slot, nested loops
// occupy successive slots. The innermost count is private to its loop.
#[derive(Default)]
struct Labels {
    // Wasm depth and whether the result of this block is discarded.
    blocks: Vec<(u32, bool)>,
    counter: u32,
    // A frame can reuse a prior frame's space, never any counter.
    scratch: u32,
    // Physical counter slot and distance from its initial value to zero.
    offset: Option<(u32, i64)>,
    sites: Vec<Site>,
    fixed_reads: Vec<FixedRead>,
    reads: Reads,
}

// Lowering records instruction positions. The locals pass converts
// these to body-relative byte offsets, including the local declarations.
// These are transient replay records, never guest data.
#[derive(Clone, Copy)]
struct Site {
    at: usize,
    action: Action,
}

#[derive(Clone, Copy)]
struct Address {
    packed: i64,
    counter: Option<u32>,
}

// Preserve the exact source spelling of the literal and the original
// typed read, including the fixed width. This table is replay-only.
struct FixedRead {
    offset: u64,
    calls: [Call; 2],
}

#[derive(Clone, Copy)]
enum Action {
    Invoke(usize),
    Initialize(u32),
    Reject {
        id: usize,
        discard: bool,
    },
    Propagate {
        slot: u32,
        depth: u32,
    },
    Adapter {
        helper: usize,
        address: Option<Address>,
    },
    Frame {
        helper: usize,
        first: u32,
    },
    Predicate(usize),
    AssertPredicate(usize),
    StatementPredicate(usize),
    ExitPredicate(usize),
    LoopPredicate(usize),
    LoopDrop,
    Entry(methods::Entry),
    Group(methods::Group),
    Local(locals::Rename),
    Copy(locals::CopyStep),
    FixedRead(usize),
    CheckedRead(usize),
    Recheck(usize),
    Guarded {
        slot: u32,
        helper: usize,
    },
    Fold(Fold),
}

fn assertion() -> Call {
    Call {
        op: Op::Assert,
        args: vec![Ty::Bool],
        ret: Ty::Void,
    }
}

fn discarded_assertion(tail: &[Step]) -> bool {
    matches!(tail, [Step::Call(c), Step::Drop, ..] if c.op == Op::Assert && c.args == [Ty::Bool] && c.ret == Ty::Void)
}

// A one-armed statement produces two identical literal units and
// discards the chosen one. Do not match the same physical word from
// Option, a unit-producing call, or even a different literal spelling.
// Keep every step preceding the final literal, including traps.
fn statement<'a>(yes: &'a [Step], no: &[Step], next: Option<&Step>) -> Option<&'a [Step]> {
    match (no, next) {
        (
            [Step::Call(Call {
                op: Op::Literal(k),
                args,
                ret: Ty::Void,
            })],
            Some(Step::Drop),
        ) if k == "0" && args.is_empty() => yes.strip_suffix(no),
        _ => None,
    }
}

fn counters(code: &Code) -> usize {
    code.iter()
        .map(|s| match s {
            Step::Bounded(a, b, _) => 1 + counters(a).max(counters(b)),
            Step::While(a, b) | Step::If(a, b) => counters(a).max(counters(b)),
            Step::Block(body) => counters(body),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

// Only a verified constant-stride window can use the same instructions
// for more than one dynamic allocation of a private buffer.
fn allocates(space: &linear::Space, code: &Code) -> bool {
    code.iter().any(|step| match step {
        Step::Call(c) => space.reserves(c),
        Step::Block(inner) => allocates(space, inner),
        Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
            allocates(space, a) || allocates(space, b)
        }
        _ => false,
    })
}

#[derive(Default)]
struct Layout {
    helpers: Vec<Helper>,
    page_views: BTreeSet<Ty>,
    event_maps: BTreeSet<usize>,
    errors: contract_errors::Plan,
    endian: endian::Plan,
    // Union of property bits observed across all method bodies.
    property_mask: Option<u8>,
    imports: u32,
    uses: Vec<usize>,
    // Only method sites have scratch slots and typed replay entries.
    direct: BTreeSet<usize>,
    // Count checks discharged by a preceding probe or a grouped entry guard.
    accepted: BTreeMap<usize, usize>,
    bindings: Vec<Binding>,
    templates: Vec<inline::Template>,
    globals: Vec<i64>,
    predicates: BTreeMap<usize, inline::Predicate>,
    retained: Vec<usize>,
    sites: Vec<Vec<Site>>,
    fixed_reads: Vec<FixedRead>,
    sentinels: BTreeMap<Call, sentinels::Sentinel>,
    // Wait for the physical adapter predicates before discounting any uses.
    rechecks: BTreeMap<(usize, Call), usize>,
    // Physical body offset, after imports and retained helper bodies.
    // Unlike sites, a single body can serve several logical methods.
    body_for_method: Vec<usize>,
}

impl Layout {
    fn intern(&mut self, c: Helper) -> u32 {
        if let Some(id) = self.helpers.iter().position(|h| h == &c) {
            self.uses[id] += 1;
            id as u32
        } else {
            self.helpers.push(c);
            self.uses.push(1);
            self.helpers.len() as u32 - 1
        }
    }

    fn collect(&mut self, code: &Code, space: &linear::Space) {
        let mut at = space.inputs.len();
        self.collect_at(code, space, &mut at);
    }

    // Consume the ordered allocation plan just as lowering will. Helper
    // use counts are physical (one per instruction, not per iteration).
    fn collect_at(&mut self, code: &Code, space: &linear::Space, at: &mut usize) {
        let mut steps = code.iter();
        while let Some(step) = steps.next() {
            let here = &code[code.len() - steps.len() - 1..];
            if let Some(write) = space.writeback(here) {
                self.intern(Helper::Window(Box::new(write.clone())));
                *at += 2;
                steps = here[write.width()..].iter();
                continue;
            }
            if space.checked_read(here).is_some() {
                // The discarded prefix has no allocation sites. Count the
                // retained read once and keep its ordinary checked adapter.
                steps = here[linear::indexed::PREFIX..].iter();
                continue;
            }
            match step {
                Step::Call(c) => {
                    if self.errors.guard(c).is_some() {
                        continue;
                    }
                    if let Some((test, _)) = headroom::detect(here, space) {
                        let id = self.intern(Helper::Headroom(test)) as usize;
                        self.direct.insert(id);
                        steps = here[headroom::WIDTH..].iter();
                        continue;
                    }
                    if let Some(tuple) =
                        arithmetic_tuple::detect(&code[..code.len() - here.len()], here, space)
                    {
                        steps = here[tuple.width()..].iter();
                        self.intern(Helper::ArithmeticTuple(tuple));
                        continue;
                    }
                    if let Some(pair) = self.endian.pair(here, space) {
                        let write = pair.writes();
                        let id = self.intern(Helper::Endian(pair)) as usize;
                        // Stores carry a hidden pointer. Only reads may
                        // be placed in the caller's ordinary local frame.
                        if write {
                            *at += 1;
                        } else {
                            self.direct.insert(id);
                        }
                        steps.next();
                        continue;
                    }
                    if matches!(c.op, Op::Unicode(Unicode::Properties)) {
                        *self.property_mask.get_or_insert(0) |=
                            unicode::observed(c, steps.as_slice());
                    }
                    let next = steps.as_slice().first();
                    // Neither member of this pair has an allocation.
                    // Count only physical uses of the remaining helpers.
                    if space
                        .literal_read(code[..code.len() - here.len()].last(), c, next)
                        .is_some()
                    {
                        steps.next();
                        continue;
                    }
                    let id = self.intern(space.helper(c)) as usize;
                    self.direct.insert(id);
                    if matches!(c.op, Op::Wrap | Op::Unwrap) {
                        if let Some(Step::Call(previous)) = code[..code.len() - here.len()].last() {
                            *self.rechecks.entry((id, previous.clone())).or_default() += 1;
                        }
                    }
                    if matches!(next, Some(Step::If(..))) {
                        self.predicates.entry(id).or_default().uses += 1;
                    } else if discarded_assertion(steps.as_slice()) {
                        self.predicates.entry(id).or_default().assertions += 1;
                    }
                    *at += usize::from(space.reserves(c));
                }
                Step::Block(body) => self.collect_at(body, space, at),
                Step::Bounded(a, b, n) => {
                    if let Some(window) = space.window(*at, a, b, *n) {
                        self.collect_at(a, space, at);
                        if let Some((_, id)) = self.guard_comparison(a, space) {
                            self.predicates.entry(id).or_default().uses += 1;
                        }
                        self.collect_at(b, space, at);
                        *at += window.extra;
                    } else {
                        self.collect_at(&unroll(a, b, *n), space, at);
                    }
                }
                Step::If(a, b) | Step::While(a, b) => {
                    self.collect_at(a, space, at);
                    self.collect_at(b, space, at);
                    if matches!(step, Step::If(..)) {
                        self.accepted_reads(&code[..code.len() - steps.len() - 1], a, b, space);
                    }
                }
                _ => {}
            }
        }
    }

    // Only the final typed comparison in a compact guard has this
    // consumer. Never skip a cast, a typed store or a private load.
    fn guard_comparison<'a>(
        &self,
        test: &'a [Step],
        space: &linear::Space,
    ) -> Option<(&'a [Step], usize)> {
        let [prefix @ .., Step::Call(
            c @ Call {
                op: Op::Arithmetic(_),
                ret: Ty::Bool,
                ..
            },
        )] = test
        else {
            return None;
        };
        // A folded bound owns this comparison even if another use of
        // the same operator has a standalone adapter elsewhere.
        if test.len() >= headroom::WIDTH
            && headroom::detect(&test[test.len() - headroom::WIDTH..], space).is_some()
        {
            return None;
        }
        let helper = space.helper(c);
        let id = self.helpers.iter().position(|h| h == &helper).unwrap();
        Some((prefix, id))
    }

    fn trailing_unit<'a>(
        &self,
        code: &'a [Step],
        space: &linear::Space,
    ) -> Option<(&'a [Step], usize)> {
        let [prefix @ .., Step::Call(
            c @ Call {
                op: Op::Literal(_),
                ret: Ty::Void,
                ..
            },
        )] = code
        else {
            return None;
        };
        let helper = space.helper(c);
        let id = self.helpers.iter().position(|h| h == &helper).unwrap();
        matches!(self.bindings[id], Binding::Constant(2)).then_some((prefix, id))
    }

    fn method(&self, index: usize) -> u32 {
        self.imports + self.retained.len() as u32 + index as u32
    }

    fn emit_adapter(
        &self,
        body: &mut locals::Emitter,
        labels: &mut Labels,
        id: usize,
        address: Option<Address>,
    ) {
        let framed = matches!(self.bindings[id], Binding::Inline(n) if self.templates[n].framed());
        labels.sites.push(Site {
            at: body.position(),
            action: if framed {
                debug_assert!(address.is_none());
                Action::Frame {
                    helper: id,
                    first: labels.scratch,
                }
            } else {
                Action::Adapter {
                    helper: id,
                    address,
                }
            },
        });
        if let Some(address) = address {
            body.instruction(&I::I64Const(address.packed));
            if let Some(slot) = address.counter {
                body.instruction(&I::LocalGet(slot)).instruction(&I::I64Add);
            }
        }
        for mut op in self.expand(self.bindings[id]) {
            if let I::LocalSet(i) | I::LocalGet(i) | I::LocalTee(i) = &mut op {
                *i += labels.scratch;
            }
            body.instruction(&op);
        }
    }

    fn lower(
        &self,
        program: &Program,
        body: &mut locals::Emitter,
        code: &[Step],
        depth: u32,
        labels: &mut Labels,
        space: &mut linear::Space,
    ) -> Res<()> {
        let mut steps = code.iter();
        let mut native_condition = false;
        while let Some(step) = steps.next() {
            let here = &code[code.len() - steps.len() - 1..];
            if let Some(write) = space.writeback(here).cloned() {
                let width = write.width();
                self.lower(program, body, &write.args, depth, labels, space)?;
                let helper = Helper::Window(Box::new(write));
                let id = self.helpers.iter().position(|h| h == &helper).unwrap();
                // Both conditional appends are in the original allocation
                // schedule. Consume the prefix slot and write to the final one.
                space.skip(1);
                let address = Address {
                    packed: space.address() + labels.offset.map_or(0, |(_, distance)| distance),
                    counter: labels.offset.map(|(slot, _)| slot),
                };
                self.emit_adapter(body, labels, id, Some(address));
                steps = here[width..].iter();
                continue;
            }
            if let Some(access) = space.checked_read(here) {
                self.lower(program, body, access, depth, labels, space)?;
                labels.sites.push(Site {
                    at: body.position(),
                    action: Action::CheckedRead(access.len()),
                });
                steps = here[linear::indexed::PREFIX + access.len()..].iter();
                continue;
            }
            // Do not turn a preceding set and the guard's first get
            // into a tee. The retained get must read the saved index.
            let rest = if matches!(step, Step::Set(_))
                && (space.checked_read(steps.as_slice()).is_some()
                    || space.writeback(steps.as_slice()).is_some())
            {
                &[][..]
            } else {
                steps.as_slice()
            };
            if let Some(fold) = labels.reads.local(step, rest, |c| self.identity(space, c)) {
                labels.sites.push(Site {
                    at: body.position(),
                    action: Action::Fold(fold),
                });
                match fold {
                    Fold::Pop(_) => {
                        body.instruction(&I::Drop);
                    }
                    Fold::Transfer {
                        helper: Some(_), ..
                    } => {
                        steps.nth(1);
                    }
                    _ => {
                        steps.next();
                    }
                }
                continue;
            }
            let next = labels.reads.next(step, rest);
            let op = match step {
                Step::Get(id) => labels.local_get(*id, body.position()),
                Step::Set(id) if matches!(next, Some(Step::Get(n)) if n == id) => {
                    steps.next();
                    I::LocalTee(*id)
                }
                Step::Set(id) => I::LocalSet(*id),
                Step::Drop => I::Drop,
                Step::Return => I::Return,
                Step::Block(inner) => {
                    let discard = exits::discarded(inner, next);
                    body.instruction(&I::Block(if discard {
                        Block::Empty
                    } else {
                        Block::Result(I64)
                    }));
                    labels.blocks.push((depth + 1, discard));
                    if discard {
                        // Move the drop inside the block. The counted loop
                        // can now omit its constant result on fallthrough.
                        steps.next();
                        let mut tail = inner.clone();
                        tail.push(Step::Drop);
                        self.lower(program, body, &tail, depth + 1, labels, space)?;
                    } else {
                        self.lower(program, body, inner, depth + 1, labels, space)?;
                    }
                    labels.blocks.pop();
                    I::End
                }
                Step::Leave(n) => {
                    let (target, discard) = labels.blocks[labels.blocks.len() - 1 - *n as usize];
                    if discard {
                        // A non-trivial exit value must still be evaluated.
                        body.instruction(&I::Drop);
                    }
                    I::Br(depth - target)
                }
                Step::Call(c) => {
                    if let Some((id, n)) = self.errors.guard(c) {
                        let discard = matches!(next, Some(Step::Drop));
                        contract_errors::reject(body, labels, id, n, discard);
                        if discard {
                            steps.next();
                        }
                        continue;
                    }
                    // A break may have real effects before its unit result.
                    // Remove only the literal and the drop at a destination
                    // that expects no value. Replay restores both before Br.
                    if let Some(Step::Leave(n)) = next {
                        let (target, discard) =
                            labels.blocks[labels.blocks.len() - 1 - *n as usize];
                        if discard {
                            if let Some((_, unit)) =
                                self.trailing_unit(std::slice::from_ref(step), space)
                            {
                                labels.sites.push(Site {
                                    at: body.position(),
                                    action: Action::Fold(Fold::Constant(unit)),
                                });
                                body.instruction(&I::Br(depth - target));
                                steps.next();
                                continue;
                            }
                        }
                    }
                    if let Some((read, address)) =
                        space.literal_read(code[..code.len() - here.len()].last(), c, next)
                    {
                        steps.next();
                        labels.sites.push(Site {
                            at: body.position(),
                            action: Action::FixedRead(
                                self.fixed_reads.len() + labels.fixed_reads.len(),
                            ),
                        });
                        labels.fixed_reads.push(FixedRead {
                            offset: address.offset,
                            calls: [c.clone(), read.clone()],
                        });
                        body.instruction(&I::I32WrapI64)
                            .instruction(&I::I64Load(address));
                        continue;
                    }
                    if let Some((test, slot)) = headroom::detect(here, space) {
                        labels.reads.take(slot);
                        body.instruction(&labels.local_get(slot, body.position()));
                        let helper = Helper::Headroom(test);
                        let id = self.helpers.iter().position(|h| h == &helper).unwrap();
                        self.emit_adapter(body, labels, id, None);
                        steps = here[headroom::WIDTH..].iter();
                        continue;
                    }
                    if let Some(tuple) =
                        arithmetic_tuple::detect(&code[..code.len() - here.len()], here, space)
                    {
                        let tail = &here[1..tuple.width()];
                        for (index, step) in tail.iter().enumerate() {
                            if let Step::Get(id) = step {
                                labels.reads.take(*id);
                                // Only the shift distance needs a physical
                                // load. It follows the ordinary alias rules.
                                if tuple.distance() == Some(index + 1) {
                                    body.instruction(&labels.local_get(*id, body.position()));
                                }
                            }
                        }
                        steps = here[tuple.width()..].iter();
                        let helper = Helper::ArithmeticTuple(tuple);
                        let id = self.helpers.iter().position(|h| h == &helper).unwrap();
                        self.emit_adapter(body, labels, id, None);
                        continue;
                    }
                    let (helper, reserved) = if let Some(pair) = self.endian.pair(here, space) {
                        steps.next();
                        let write = pair.writes();
                        (Helper::Endian(pair), write)
                    } else {
                        (space.helper(c), space.reserves(c))
                    };
                    let id = self.helpers.iter().position(|h| h == &helper).unwrap();
                    if matches!(c.op, Op::Wrap | Op::Unwrap)
                        && self
                            .repeated(&code[..code.len() - here.len()], id)
                            .is_some()
                    {
                        labels.sites.push(Site {
                            at: body.position(),
                            action: Action::Recheck(id),
                        });
                        continue;
                    }
                    if discarded_assertion(steps.as_slice()) {
                        if let Some(binding) = self.guard(id) {
                            labels.sites.push(Site {
                                at: body.position(),
                                action: Action::AssertPredicate(id),
                            });
                            for op in self.expand(binding) {
                                body.instruction(&op);
                            }
                            steps.nth(1);
                            continue;
                        }
                    }
                    if let Some(Step::If(yes, no)) = next {
                        if let Some(binding) = self.predicate(id) {
                            labels.sites.push(Site {
                                at: body.position(),
                                action: if exits::conditional(
                                    yes,
                                    no,
                                    steps.as_slice().get(1),
                                    &labels.blocks,
                                    depth,
                                )
                                .is_some()
                                {
                                    Action::ExitPredicate(id)
                                } else if statement(yes, no, steps.as_slice().get(1)).is_some() {
                                    Action::StatementPredicate(id)
                                } else {
                                    Action::Predicate(id)
                                },
                            });
                            for op in self.expand(binding) {
                                body.instruction(&op);
                            }
                            native_condition = true;
                            continue;
                        }
                    }
                    let address = reserved.then(|| Address {
                        packed: space.address() + labels.offset.map_or(0, |(_, distance)| distance),
                        counter: labels.offset.map(|(slot, _)| slot),
                    });
                    if matches!(self.bindings[id], Binding::Constant(_)) {
                        let discarded = match next {
                            Some(Step::Drop) => Some(Fold::Constant(id)),
                            Some(Step::Set(slot)) if labels.reads.unused(*slot) => {
                                Some(Fold::Store { id, slot: *slot })
                            }
                            _ => None,
                        };
                        if let Some(fold) = discarded {
                            steps.next();
                            labels.sites.push(Site {
                                at: body.position(),
                                action: Action::Fold(fold),
                            });
                            continue;
                        }
                    }
                    self.emit_adapter(body, labels, id, address);
                    continue;
                }
                Step::Invoke(name) => {
                    let target = program
                        .methods
                        .iter()
                        .position(|m| &m.name == name)
                        .unwrap();
                    labels.sites.push(Site {
                        at: body.position(),
                        action: Action::Invoke(target),
                    });
                    body.instruction(&I::Call(self.method(target)));
                    self.errors.propagate(name, body, labels, depth);
                    continue;
                }
                Step::If(yes, no) => {
                    if !std::mem::take(&mut native_condition) {
                        body.instruction(&I::I32WrapI64);
                    }
                    if let Some((inverted, distance)) =
                        exits::conditional(yes, no, next, &labels.blocks, depth)
                    {
                        if inverted {
                            body.instruction(&I::I32Eqz);
                        }
                        body.instruction(&I::BrIf(distance));
                        steps.next();
                        continue;
                    }
                    let guard = &code[..code.len() - here.len()];
                    let mut arm = |body: &mut locals::Emitter, branch: &[Step], taken| {
                        let tail = if let Some((prefix, action)) =
                            self.guarded_site(guard, branch, taken, space)
                        {
                            self.lower(program, body, &branch[..prefix], depth + 1, labels, space)?;
                            labels.sites.push(Site {
                                at: body.position(),
                                action,
                            });
                            &branch[prefix + 1..]
                        } else {
                            branch
                        };
                        self.lower(program, body, tail, depth + 1, labels, space)
                    };
                    if let Some(branch) = statement(yes, no, next) {
                        steps.next();
                        body.instruction(&I::If(Block::Empty));
                        arm(body, branch, true)?;
                    } else {
                        body.instruction(&I::If(Block::Result(I64)));
                        arm(body, yes, true)?;
                        body.instruction(&I::Else);
                        arm(body, no, false)?;
                    }
                    I::End
                }
                Step::Bounded(test, inner, n) => {
                    let Some(window) = space.window(0, test, inner, *n) else {
                        self.lower(
                            program,
                            body,
                            &unroll(test, inner, *n),
                            depth,
                            labels,
                            space,
                        )?;
                        continue;
                    };
                    // Count remaining bytes when addressing repeated
                    // snapshots. At iteration i, (base + n*stride)
                    // + (i-n)*stride is the original planned address.
                    // The last guard at i=n still owns its own slots.
                    let distance = i64::from(*n) * window.stride;
                    let previous = labels.offset;
                    if window.extra != 0 {
                        labels.offset = Some((labels.counter, distance));
                    }
                    let slot = labels.counter;
                    labels.counter += 1;
                    // A false guard exits before the scratch counter
                    // is read. A true final guard still traps, including
                    // when the last legal body just used the final slot.
                    body.instruction(&I::I64Const(-distance))
                        .instruction(&I::LocalSet(slot))
                        .instruction(&I::Loop(Block::Empty));
                    let native = self.guard_comparison(test, space).and_then(|(prefix, id)| {
                        self.predicate(id).map(|template| (prefix, id, template))
                    });
                    if let Some((prefix, id, template)) = native {
                        self.lower(program, body, prefix, depth + 1, labels, space)?;
                        labels.sites.push(Site {
                            at: body.position(),
                            action: Action::LoopPredicate(id),
                        });
                        for op in self.expand(template) {
                            body.instruction(&op);
                        }
                    } else {
                        self.lower(program, body, test, depth + 1, labels, space)?;
                        body.instruction(&I::I64Eqz).instruction(&I::I32Eqz);
                    }
                    body.instruction(&I::If(Block::Empty))
                        .instruction(&I::LocalGet(slot))
                        .instruction(&I::I64Eqz)
                        .instruction(&I::If(Block::Empty))
                        .instruction(&I::Unreachable)
                        .instruction(&I::End);
                    // Fold only a known unit literal paired with the
                    // implicit drop. Preserve its exact replay site.
                    if let Some((prefix, id)) = self.trailing_unit(inner, space) {
                        self.lower(program, body, prefix, depth + 2, labels, space)?;
                        labels.sites.push(Site {
                            at: body.position(),
                            action: Action::Fold(Fold::Constant(id)),
                        });
                    } else {
                        self.lower(program, body, inner, depth + 2, labels, space)?;
                        body.instruction(&I::Drop);
                    }
                    labels.counter -= 1;
                    labels.offset = previous;
                    space.skip(window.extra);
                    body.instruction(&I::LocalGet(slot))
                        .instruction(&I::I64Const(window.stride))
                        .instruction(&I::I64Add)
                        .instruction(&I::LocalSet(slot))
                        .instruction(&I::Br(1))
                        .instruction(&I::End)
                        .instruction(&I::End);
                    if matches!(next, Some(Step::Drop)) {
                        steps.next();
                        labels.sites.push(Site {
                            at: body.position(),
                            action: Action::LoopDrop,
                        });
                        continue;
                    }
                    I::I64Const(2)
                }
                Step::While(test, inner) => {
                    body.instruction(&I::Block(Block::Empty))
                        .instruction(&I::Loop(Block::Empty));
                    self.lower(program, body, test, depth + 2, labels, space)?;
                    body.instruction(&I::I64Eqz).instruction(&I::BrIf(1));
                    self.lower(program, body, inner, depth + 2, labels, space)?;
                    body.instruction(&I::Drop)
                        .instruction(&I::Br(0))
                        .instruction(&I::End)
                        .instruction(&I::End);
                    I::I64Const(2)
                }
                _ => return Err("cannot execute a specification at runtime".into()),
            };
            body.instruction(&op);
        }
        Ok(())
    }
}

fn encode(program: &Program) -> Res<(Vec<u8>, Layout)> {
    encode_with(program, false, BTreeSet::new())
}

fn encode_with(
    program: &Program,
    shared_codec: bool,
    page_views: BTreeSet<Ty>,
) -> Res<(Vec<u8>, Layout)> {
    let mut spaces = linear::Space::plans(program);
    linear::Space::prepare_writebacks(program, &mut spaces);
    linear::Space::plan_records(program, &mut spaces);
    let mut layout = Layout {
        page_views,
        errors: contract_errors::Plan::new(program, &spaces).unwrap_or_default(),
        endian: endian::Plan::new(program, &spaces),
        ..Layout::default()
    };
    let mut roots = Vec::new();
    for (f, space) in program.methods.iter().zip(&spaces) {
        let before = (!layout.page_views.is_empty()).then(|| layout.uses.clone());
        if !space.inputs.is_empty() {
            layout.intern(Helper::ArrayInput);
        }
        layout.collect(&f.code, space);
        if let Some(counts) = before {
            roots.push(page::Dependencies::of(f, &layout.uses, &counts));
        }
    }
    let mut pool = Pool {
        shared_codec,
        data: if shared_codec {
            vec![0; xdr::BUFFER]
        } else {
            Vec::new()
        },
        ..Pool::default()
    };
    let mut adapters = Vec::new();
    let initializer = (!layout.page_views.is_empty()).then(|| layout.intern(Helper::Page));
    let mut orders = Vec::new();
    let mut signs = Vec::new();
    while let Some(c) = layout.helpers.get(adapters.len()).cloned() {
        let argc = c.argc() as u32;
        if let Helper::Typed(
            call @ Call {
                op: Op::Bits(BitOp::Sign { .. }),
                ..
            },
        ) = &c
        {
            signs.push((adapters.len(), call.clone()));
            adapters.push(Adapter::default());
            continue;
        }
        if let Some((op, ty)) = c.word_order() {
            orders.push((adapters.len(), op.to_owned(), ty.clone()));
            adapters.push(Adapter::default());
            continue;
        }
        let mut body = Body::new(&mut pool, &mut layout, &program.defs, argc);
        match &c {
            Helper::Typed(call) => {
                body.probe = matches!(call.op, Op::Accepts(_));
                body.optional = matches!(
                    call.op,
                    Op::Optional(Optional::Arithmetic(_) | Optional::Narrow(_))
                );
                body.adapter(call);
            }
            Helper::Buffer(call) => body.buffer(call)?,
            Helper::Keyed(call) => body.prepared_key(call)?,
            Helper::Endian(pair) => body.byte_codec(pair.codec(), true),
            Helper::ArithmeticTuple(tuple) => body.arithmetic_tuple(tuple),
            Helper::Headroom(_) => body.checked_headroom(),
            Helper::Window(_) => body.write_window(),
            Helper::Word(ty, part) => body.unpack_word(ty, *part),
            Helper::Pack(ty) => body.pack_words(ty),
            Helper::Div128(ty) => body.divide128(ty),
            Helper::MulHigh => {
                let high = body.split_product(0, 1);
                body.ops(&[I::LocalGet(high)]);
            }
            Helper::Vector(n) => body.new_vector(*n),
            Helper::ArrayInput => body.copy_input(),
            // Static bytes are final only after every adapter has emitted.
            Helper::Page => {}
        }
        adapters.push(body.finish(argc));
    }
    // Keep a comparison in its original logical slot. Wait until every
    // other adapter has registered its imports, including SDK calls and
    // private validation helpers. Reuse numeric accessors only if we can
    // eliminate the import entirely without adding a decoder.
    let reuse = !pool.hosts.contains(&"obj_cmp")
        && orders.iter().all(|(_, _, ty)| {
            layout.helpers.contains(&Helper::Word(ty.clone(), 0))
                && (!matches!(ty, Ty::I128 | Ty::U128)
                    || layout.helpers.contains(&Helper::Word(ty.clone(), 1)))
        });
    for (id, op, ty) in orders {
        let mut body = Body::new(&mut pool, &mut layout, &program.defs, 2);
        if reuse {
            body.word_order(&op, &ty);
        } else {
            body.arithmetic(&op, &ty);
        }
        adapters[id] = body.finish(2);
    }
    for (id, call) in signs {
        let mut body = Body::new(&mut pool, &mut layout, &program.defs, 1);
        body.adapter(&call);
        adapters[id] = body.finish(1);
    }
    // Independent methods share the same private area. Plans that pass
    // a private descriptor already include disjoint space for their leaves.
    let start = pool.data.len().next_multiple_of(8);
    let total = start + spaces.iter().map(linear::Space::bytes).max().unwrap_or(0);
    if !shared_codec && initializer.is_none() {
        let share = xdr::eligible(&pool, &layout, &adapters, &spaces, total);
        let views = if program.defs.optimization == crate::OptimizationGoal::Memory
            && !spaces.iter().any(|s| s.observes_handles)
            && !program
                .methods
                .iter()
                .any(|f| f.locals.iter().any(|t| matches!(t, Ty::Array(..))))
        {
            page::plan(&program.defs, &layout, &adapters, total)
        } else {
            BTreeSet::new()
        };
        if share || !views.is_empty() {
            return encode_with(program, share, views);
        }
    }
    pool.merge_record_constructors(program, &layout, &mut adapters);
    pool.merge_empty(&layout, &mut adapters);
    let cached = key_cache::reserve(&program.defs, &layout, &mut adapters, &spaces, start, total);
    let (start, total) = (start + cached, total + cached);
    tagged::refine(program, &layout, &mut adapters);
    let warm = initializer
        .map(|init| page::install(&mut pool, &mut layout, &mut adapters, init, &roots))
        .unwrap_or_default();
    layout.imports = pool.hosts.len() as u32;
    layout.prepare_predicates(&adapters);
    layout.sentinels(&adapters);
    let groups = methods::Group::plan(program, &mut layout, &adapters);
    let mut bodies = layout.compact(&adapters, total.next_multiple_of(8))?;
    let page_target = page::target(&layout, initializer)?;
    let mut types = w::TypeSection::new();
    let mut signatures = BTreeMap::new();
    let mut signature = |n: usize| {
        *signatures.entry(n).or_insert_with(|| {
            let id = types.len();
            types.ty().function(vec![I64; n], [I64]);
            id
        })
    };
    let mut imports = w::ImportSection::new();
    for id in pool.hosts {
        let (_, module, field, args, _) = host::get(id).unwrap();
        imports.import(
            module,
            field,
            w::EntityType::Function(signature(args.len())),
        );
    }
    let mut fns = w::FunctionSection::new();
    for &id in &layout.retained {
        fns.function(signature(layout.helpers[id].argc()));
    }
    let mut methods = methods::Bodies::default();
    for ((f, mut space), group) in program.methods.iter().zip(spaces).zip(groups) {
        space.relocate(start);
        let sig = &program.defs.functions[&f.name];
        let argc = sig.args.len();
        let mut func = locals::Emitter::default();
        for &slot in &std::mem::take(&mut space.inputs) {
            let helper = layout
                .helpers
                .iter()
                .position(|h| matches!(h, Helper::ArrayInput))
                .unwrap();
            func.instruction(&I::LocalGet(slot))
                .instruction(&I::I64Const(space.address()));
            for op in layout.expand(layout.bindings[helper]) {
                func.instruction(&op);
            }
            func.instruction(&I::LocalSet(slot));
        }
        let mut labels = Labels {
            counter: f.locals.len() as u32,
            scratch: (f.locals.len() + counters(&f.code)) as u32,
            reads: Reads::new(f, argc, sig.public, |call| layout.identity(&space, call))?,
            ..Labels::default()
        };
        let mut code = f.code.as_slice();
        if let Some(target) = page_target.filter(|_| sig.public && warm.contains(f.name.as_str())) {
            page::emit(target, &mut func, &mut labels);
        }
        if let Some(group) = group {
            let range = group.bounds();
            layout.lower(
                program,
                &mut func,
                &code[..range.start],
                0,
                &mut labels,
                &mut space,
            )?;
            group.emit(&layout, &mut func, &mut labels);
            code = &code[range.end..];
        }
        layout.lower(program, &mut func, code, 0, &mut labels, &mut space)?;
        layout.fixed_reads.extend(labels.fixed_reads);
        func.instruction(&I::End);
        let (func, sites) = func.finish(argc, f.locals.len(), labels.sites);
        layout.sites.push(sites);
        methods.add(sig.public.then_some(f.name.as_str()), argc, func);
    }
    let mut exports = methods.write(&mut layout, &adapters, signature, &mut fns, &mut bodies);
    let mut memory = w::MemorySection::new();
    memory.memory(w::MemoryType {
        minimum: if initializer.is_some() {
            0
        } else {
            (total as u64).div_ceil(65536).max(1)
        },
        maximum: None,
        memory64: false,
        shared: false,
        page_size_log2: None,
    });
    exports.export("memory", w::ExportKind::Memory, 0);
    let mut module = w::Module::new();
    module.section(&types);
    if !imports.is_empty() {
        module.section(&imports);
    }
    module.section(&fns).section(&memory);
    if !layout.globals.is_empty() {
        let mut globals = w::GlobalSection::new();
        let ty = w::GlobalType {
            val_type: I64,
            mutable: false,
            shared: false,
        };
        for &value in &layout.globals {
            globals.global(ty, &w::ConstExpr::i64_const(value));
        }
        module.section(&globals);
    }
    module.section(&exports).section(&bodies);
    // Wasm initializes linear memory to zero. Leave trailing padding and
    // reusable scratch space out of the serialized data segment.
    if let Some(last) = pool.data.iter().rposition(|b| *b != 0) {
        pool.data.truncate(last + 1);
        let mut data = w::DataSection::new();
        data.active(0, &w::ConstExpr::i32_const(0), pool.data);
        module.section(&data);
    }
    module.section(&w::CustomSection {
        name: "contractspecv0".into(),
        data: abi::encode(program).into(),
    });
    module.section(&w::CustomSection {
        name: "contractmetav0".into(),
        data: abi::metadata(&program.defs).into(),
    });
    use soroban_env_common::meta;
    module.section(&w::CustomSection {
        name: meta::ENV_META_V0_SECTION_NAME.into(),
        data: meta::XDR.as_slice().into(),
    });
    let bytes = module.finish();
    wasmparser::Validator::new()
        .validate_all(&bytes)
        .map_err(|e| format!("invalid generated Wasm: {e}"))?;
    Ok((bytes, layout))
}

pub(super) fn emit(program: &Program) -> Res<Vec<u8>> {
    Ok(encode(program)?.0)
}

pub(super) use lift::decode;

#[cfg(test)]
#[path = "../../../tests/internal/lowering.rs"]
mod lowering_tests;
