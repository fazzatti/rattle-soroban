//! Optimize pure, total-on-valid-input word checks at an SDK entry.
//! For short groups see `group`. For frequently repeated pairs,
//! both parameter slots keep their original words. The helper returns
//! its second operand and can supply the first read of the method.
mod group;
use super::*;
pub(in crate::soroban::backend) use group::Group;
use wasm_encoder::Encode;
use wasmparser::{BinaryReader, FunctionBody, Operator as W, OperatorsReader};

// Each distinct application saves two instructions and at least three
// bytes with a one- or two-byte function index. Thirteen instructions
// plus a function cost less rent than 24 instructions on protocol 30.
// Require an existing binary signature and count shared code only once.
const MIN: usize = 12;

#[derive(Clone, Copy)]
pub(in crate::soroban::backend) struct Entry {
    helpers: [usize; 2],
    target: u32,
    forward_first: bool,
}

fn typed(layout: &Layout, id: usize) -> Option<(&Call, i32)> {
    let Helper::Typed(c) = layout.helpers.get(id)? else {
        return None;
    };
    let tag = match (&c.op, c.args.as_slice(), &c.ret) {
        (Op::Check, [Ty::U32], Ty::U32) => 4,
        (Op::Check, [Ty::I32], Ty::I32) => 5,
        _ => return None,
    };
    Some((c, tag))
}

fn stores_second(op: &W<'_>) -> bool {
    matches!(
        op,
        W::LocalSet { local_index: 1 } | W::LocalTee { local_index: 1 }
    )
}

impl Entry {
    pub(in crate::soroban::backend) fn lift(
        self,
        input: &mut OperatorsReader<'_>,
        layout: &Layout,
        code: &mut Code,
    ) -> Res<()> {
        let first = u32::from(self.forward_first);
        if !matches!(input.read(), Ok(W::LocalGet { local_index }) if local_index == first)
            || !matches!(input.read(), Ok(W::LocalGet { local_index }) if local_index == 1 - first)
            || !matches!(input.read(), Ok(W::Call { function_index }) if function_index == self.target)
            || (!self.forward_first && !input.clone().read().as_ref().is_ok_and(stores_second))
        {
            return Err("incorrect paired entry check".into());
        }
        let [x, y] = self.helpers.map(|id| typed(layout, id));
        let (Some((left, a)), Some((right, b))) = (x, y) else {
            return Err("expected an integer entry check".into());
        };
        if self.forward_first && a != b {
            return Err("cannot reverse different entry checks".into());
        }
        code.extend([
            Step::Get(0),
            Step::Call(left.clone()),
            Step::Set(0),
            Step::Get(1),
            Step::Call(right.clone()),
        ]);
        if self.forward_first {
            code.extend([Step::Set(1), Step::Get(0)]);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Prefix {
    begin: usize,
    end: usize,
    helpers: [usize; 2],
    tags: [i32; 2],
}

// Both the logical operation and the final physical adapter must match.
// A check with an extra validation, import, relocation or effect is not
// interchangeable, even if no current Rust type can produce that shape.
fn direct(layout: &Layout, adapters: &[Adapter], id: usize) -> Option<(u32, i32)> {
    let (_, tag) = typed(layout, id)?;
    let Binding::Call(target) = layout.bindings[id] else {
        return None;
    };
    let i = target.checked_sub(layout.imports)? as usize;
    let adapter = &adapters[layout.retained[i]];
    pure(adapter, tag).then_some((target, tag))
}

fn pure(adapter: &Adapter, tag: i32) -> bool {
    adapter.locals == 0
        && adapter.checks.is_empty()
        && adapter.dynamic.is_empty()
        && matches!(adapter.ops.as_slice(),[
            I::LocalGet(0),I::I32WrapI64,I::I32Const(t),I::I32Ne,
            I::If(Block::Empty),I::Unreachable,I::End,I::LocalGet(0)
        ] if *t==tag)
}

fn prefix(
    body: &BodyBytes<'_>,
    sites: &[Site],
    layout: &Layout,
    adapters: &[Adapter],
) -> Option<(Prefix, Option<usize>)> {
    if body.export.is_none() || body.arity < 2 {
        return None;
    }
    let [first, second, rest @ ..] = sites else {
        return None;
    };
    let f = FunctionBody::new(BinaryReader::new(&body.bytes, 0));
    let mut input = f.get_operators_reader().ok()?;
    let begin = input.original_position();
    let mut helpers = [0; 2];
    let mut tags = [0; 2];
    for (i, site) in [first, second].into_iter().enumerate() {
        let Action::Adapter {
            helper,
            address: None,
        } = site.action
        else {
            return None;
        };
        let (target, tag) = direct(layout, adapters, helper)?;
        if !matches!(input.read(),Ok(W::LocalGet{local_index}) if local_index==i as u32)
            || input.original_position() != site.at
            || !matches!(input.read(),Ok(W::Call{function_index}) if function_index==target)
            || (i == 0 && !matches!(input.read(), Ok(W::LocalSet { local_index: 0 })))
        {
            return None;
        }
        helpers[i] = helper;
        tags[i] = tag;
    }
    let end = input.original_position();
    let limit = rest.first().map_or(usize::MAX, |s| s.at);
    let store = input.read().ok()?;
    if !stores_second(&store) || input.original_position() > limit {
        return None;
    }
    // Only equal checks commute. A set leaves both words unmodified,
    // so reversing the operands supplies the next get 0 on the stack.
    // A tee would leave word 1 there too. Even an erased replay site
    // on the get can name a different logical slot, so leave it intact.
    let through_get = (tags[0] == tags[1]
        && matches!(store, W::LocalSet { .. })
        && matches!(input.read(), Ok(W::LocalGet { local_index: 0 }))
        && input.original_position() <= limit)
        .then_some(input.original_position());
    Some((
        Prefix {
            begin,
            end,
            helpers,
            tags,
        },
        through_get,
    ))
}

fn checker(tags: [i32; 2]) -> w::Function {
    let mut body = w::Function::new([]);
    for (slot, tag) in tags.into_iter().enumerate() {
        body.instruction(&I::LocalGet(slot as u32))
            .instruction(&I::I64Const(i64::from(tag)))
            .instruction(&I::I64Xor);
    }
    // OR cannot cancel two errors. Wrapping once after the OR ignores
    // only the two payloads; every one of the low 32 bits is checked.
    body.instruction(&I::I64Or)
        .instruction(&I::I32WrapI64)
        .instruction(&I::If(Block::Empty))
        .instruction(&I::Unreachable)
        .instruction(&I::End)
        .instruction(&I::LocalGet(1))
        .instruction(&I::End);
    body
}

pub(super) fn combine(
    methods: &mut [BodyBytes<'_>],
    order: &[usize],
    layout: &mut Layout,
    adapters: &[Adapter],
) -> Vec<w::Function> {
    if order.len() < MIN
        || !methods.iter().any(|m| m.arity == 2)
        || layout.method(order.len() + 3) >= 1 << 14
    {
        return vec![];
    }
    // Aliases may have different logical types or erased sites. An
    // ineligible alias vetoes the rewrite for its entire physical body.
    let mut selected = Vec::with_capacity(order.len());
    for (i, &physical) in layout.body_for_method.iter().enumerate() {
        let candidate = prefix(&methods[i], &layout.sites[i], layout, adapters);
        if physical == selected.len() {
            selected.push(candidate);
        } else {
            // Keep the ordinary pair if any alias needs the following
            // read for its own replay. Never remove a logical site.
            match (&mut selected[physical], candidate) {
                (Some((a, read)), Some((b, next))) if *a == b => {
                    if *read != next {
                        *read = None;
                    }
                }
                (slot, _) => *slot = None,
            }
        }
    }
    let mut uses = BTreeMap::new();
    for (p, _) in selected.iter().flatten() {
        *uses.entry(p.tags).or_insert(0usize) += 1;
    }
    let mut functions = Vec::new();
    let mut calls = BTreeMap::new();
    for (tags, count) in uses {
        if count < MIN {
            continue;
        }
        let target = layout.method(order.len() + functions.len());
        functions.push(checker(tags));
        let orders = [0, 1].map(|first| {
            let mut bytes = Vec::new();
            for op in [I::LocalGet(first), I::LocalGet(1 - first), I::Call(target)] {
                op.encode(&mut bytes);
            }
            bytes
        });
        calls.insert(tags, (target, orders));
    }
    for (i, &physical) in layout.body_for_method.iter().enumerate() {
        let Some((p, through_get)) = selected[physical] else {
            continue;
        };
        let Some((target, orders)) = calls.get(&p.tags) else {
            continue;
        };
        let forward_first = through_get.is_some();
        let end = through_get.unwrap_or(p.end);
        let bytes = &orders[usize::from(forward_first)];
        if order[physical] == i {
            methods[i].bytes.splice(p.begin..end, bytes.iter().copied());
        }
        // Local indices and the declaration vector are unchanged.
        // Retain every subsequent replay site, including erased ones.
        let saved = end - p.begin - bytes.len();
        let sites = &mut layout.sites[i];
        sites.remove(0);
        sites[0] = Site {
            at: p.begin,
            action: Action::Entry(Entry {
                helpers: p.helpers,
                target: *target,
                forward_first,
            }),
        };
        for site in &mut sites[1..] {
            site.at -= saved;
        }
    }
    functions
}

#[cfg(test)]
#[path = "../../../../tests/internal/entry.rs"]
mod tests;
