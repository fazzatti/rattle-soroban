use crate::{completion::enclosing, infer::callee, sdk, sdk_docs::markup, symbols::Kind, Document};
use serde_json::{json, Value};

impl Document {
    pub fn signature(&self, byte: usize) -> Option<Value> {
        let s = &self.src;
        if s.in_trivia(byte) {
            return None;
        }
        let mut open = enclosing(s, byte)?;
        while s.word(open) != "(" && !(s.word(open) == "[" && open > 0 && s.word(open - 1) == "!") {
            if s.word(open) == "{" {
                return None;
            }
            open = s.parent(open)?;
        }
        let last = open.checked_sub(1)?;
        let is_macro = s.word(last) == "!";
        let (i, _) = callee(s, last.checked_sub(usize::from(is_macro))?)?;
        if i > 0 && matches!(s.word(i - 1), "fn" | "conditions") {
            return None;
        }
        let name = s.word(i);
        let active = (open + 1..s.tokens.len())
            .take_while(|&j| s.start(j) < byte)
            .filter(|&j| s.parent(j) == Some(open) && s.word(j) == ",")
            .count();
        if is_macro {
            let (_, label, docs) = crate::language::lookup(crate::language::MACROS, name)?;
            let args = label.split_once(['(', '['])?.1.split_once([')', ']'])?.0;
            return Some(help(
                label,
                &sdk::arguments(args),
                active,
                markup((*docs).into()),
            ));
        }
        let receiver = i.checked_sub(1).and_then(|j| self.receiver(j));
        if let Some(r) = &receiver {
            if let Some(call) = self.generated_call(r, name) {
                let params: Vec<_> = call.params.iter().map(String::as_str).collect();
                return Some(help(&call.label(), &params, active, json!(call.docs)));
            }
            if let Some(member) = self
                .sdk_type(&r.ty)
                .and_then(|entry| entry.members(r.instance).get(name).map(|m| (entry, m)))
            {
                let (entry, variant) = member;
                return Some(help(
                    &variant.label,
                    &sdk::arguments(variant.payload()?),
                    active,
                    markup(variant.help(entry, false)),
                ));
            }
            if let Some(method) = self.sdk_methods(&r.ty, r.instance).find(|m| m.name == name) {
                return Some(help(
                    method.label,
                    &method.params,
                    active,
                    markup(self.method_help(&r.ty, method, false)),
                ));
            }
        }
        let d = self.resolve(i)?;
        if !matches!(
            d.kind,
            Kind::Method | Kind::Function | Kind::Event | Kind::Conditions
        ) {
            return None;
        }
        let params: Vec<_> = self
            .index
            .children(d.name)
            .map(|d| d.label.as_str())
            .collect();
        let label = if d.kind == Kind::Event {
            format!("{name}({})", params.join(", "))
        } else {
            d.label.clone()
        };
        Some(help(&label, &params, active, json!(d.doc(s))))
    }
}

fn help(label: &str, params: &[&str], active: usize, doc: Value) -> Value {
    let params: Vec<_> = params.iter().map(|p| json!({"label":p})).collect();
    json!({"activeSignature":0,"activeParameter":active.min(params.len().saturating_sub(1)),
        "signatures":[{"label":label,"parameters":params,"documentation":doc}]})
}
