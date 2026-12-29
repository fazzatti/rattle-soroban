//! Share identical Wasm bodies. Keep public and private calling conventions
//! separate. Each source call retains its logical target for checked replay
//! even if a forward reference now points to an earlier physical function.
mod entry;
use super::*;
pub(super) use entry::{Entry, Group};

struct BodyBytes<'a> {
    export: Option<&'a str>,
    arity: usize,
    bytes: Vec<u8>,
}

impl BodyBytes<'_> {
    // Re-encode just direct, typed method calls. Helper and import indices
    // precede all methods. Shorter LEB operands move later replay sites,
    // including zero-byte aliases, by exactly the number of bytes saved.
    fn relocate(&mut self, first: u32, physical: &[usize], sites: &mut [Site]) {
        use w::Encode;
        let mut out = Vec::new();
        let mut copied = 0;
        let mut expected = Vec::new();
        for site in sites {
            let at = site.at;
            site.at = out.len() + (at - copied);
            let Action::Invoke(target) = site.action else {
                continue;
            };
            let dest = physical[target];
            if dest == target {
                continue;
            }
            expected.clear();
            I::Call(first + target as u32).encode(&mut expected);
            assert!(self.bytes[at..].starts_with(&expected));
            out.extend_from_slice(&self.bytes[copied..at]);
            I::Call(first + dest as u32).encode(&mut out);
            copied = at + expected.len();
        }
        if copied != 0 {
            out.extend_from_slice(&self.bytes[copied..]);
            self.bytes = out;
        }
    }
}

#[derive(Default)]
pub(super) struct Bodies<'a> {
    methods: Vec<BodyBytes<'a>>,
}

impl<'a> Bodies<'a> {
    pub(super) fn add(&mut self, export: Option<&'a str>, arity: usize, function: w::Function) {
        self.methods.push(BodyBytes {
            export,
            arity,
            bytes: function.into_raw_body(),
        });
    }

    pub(super) fn write(
        mut self,
        layout: &mut Layout,
        adapters: &[Adapter],
        mut signature: impl FnMut(usize) -> u32,
        functions: &mut w::FunctionSection,
        code: &mut w::CodeSection,
    ) -> w::ExportSection {
        let mut exports = w::ExportSection::new();
        let mut order = Vec::new();
        let mut shared = BTreeMap::new();
        for (index, body) in self.methods.iter().enumerate() {
            // Compare before relocation. Exact body equality includes
            // every local declaration, scratch address and call operand.
            // All signatures take i64 words and return one i64.
            let next = order.len();
            let physical = *shared
                .entry((body.export.is_some(), body.arity, body.bytes.as_slice()))
                .or_insert(next);
            layout.body_for_method.push(physical);
            if physical == next {
                order.push(index);
            }
            if let Some(name) = body.export {
                exports.export(name, w::ExportKind::Func, layout.method(physical));
            }
        }
        let first = layout.method(0);
        for (body, sites) in self.methods.iter_mut().zip(&mut layout.sites) {
            body.relocate(first, &layout.body_for_method, sites);
        }
        // Physical method indices and the original alias sets are final.
        // New non-exported functions follow the last distinct method.
        let pairs = entry::combine(&mut self.methods, &order, layout, adapters);
        for index in order {
            let body = &self.methods[index];
            functions.function(signature(body.arity));
            code.raw(&body.bytes);
        }
        for pair in pairs {
            functions.function(signature(2));
            code.function(&pair);
        }
        exports
    }
}

#[cfg(test)]
#[path = "../../../tests/internal/shared_bodies.rs"]
mod tests;
