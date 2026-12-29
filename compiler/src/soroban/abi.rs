//! Contract interface shared by Stellar CLI, SDK clients and explorers.
use super::*;
use stellar_xdr::*;

pub fn encode(program: &Program) -> Vec<u8> {
    let methods = program
        .methods
        .iter()
        .map(|m| (m.name.as_str(), &program.defs.functions[&m.name]));
    specification(&program.defs, methods)
}

pub(super) fn specification<'a>(
    defs: &Defs,
    methods: impl Iterator<Item = (&'a str, &'a super::Signature)>,
) -> Vec<u8> {
    let mut entries: Vec<_> = defs
        .types
        .iter()
        .filter(|(k, _)| !defs.hidden.contains(*k) && !defs.names.local_records.contains(*k))
        .map(|(k, d)| schema::entry(k, d, defs))
        .collect();
    for (id, e) in &defs.events {
        if defs.hidden.contains(id) {
            continue;
        }
        entries.push(schema::event(id, e, defs));
    }
    for (name, s) in methods {
        if !s.public {
            continue;
        }
        entries.push(schema::function(name, s, defs));
    }
    entries
        .iter()
        .flat_map(|e| e.to_xdr(Limits::none()).unwrap())
        .collect()
}

pub(super) fn metadata(defs: &Defs) -> Vec<u8> {
    // The build entries have a fixed order. Source entries follow in key
    // order regardless of how their modules and declarations were arranged.
    let source = defs.metadata.iter().map(|(k, v)| (k.as_str(), v.as_str()));
    BUILD_METADATA
        .into_iter()
        .chain(source)
        .flat_map(|(key, val)| {
            ScMetaEntry::ScMetaV0(ScMetaV0 {
                key: key.try_into().unwrap(),
                val: val.try_into().unwrap(),
            })
            .to_xdr(Limits::none())
            .unwrap()
        })
        .collect()
}

// Only SDK contract modules shake their specs. Imported interfaces and
// explicit standalone declarations must retain the original wire surface.
pub(super) fn select_exports(defs: &mut Defs, methods: &[Method]) {
    fn visit(ty: &Ty, work: &mut Vec<String>) {
        match ty {
            Ty::Named(name) => work.push(name.clone()),
            Ty::Vec(t) | Ty::Option(t) => visit(t, work),
            Ty::Tuple(ts) => ts.iter().for_each(|t| visit(t, work)),
            Ty::Map(k, v) | Ty::Result(k, v) => {
                visit(k, work);
                visit(v, work);
            }
            _ => {}
        }
    }

    fn scan(code: &[Step], work: &mut Vec<String>) {
        for step in code {
            match step {
                Step::Invoke(f) => work.push(f.clone()),
                Step::Block(body) => scan(body, work),
                Step::If(a, b) | Step::While(a, b) | Step::Bounded(a, b, _) => {
                    scan(a, work);
                    scan(b, work);
                }
                Step::Call(c) => match &c.op {
                    Op::Event(id) | Op::Guard(_, Some(id)) => work.push(id.clone()),
                    // A private Result::Err carries data inside the guest.
                    // Only an exported signature or a reachable panic path
                    // marks its error type for the SDK contract spec.
                    _ => {}
                },
                _ => {}
            }
        }
    }

    let mut work = vec![];
    for (name, sig) in &defs.functions {
        if sig.public {
            work.push(name.clone());
            visit(&sig.ret, &mut work);
            for (_, ty) in &sig.args {
                visit(ty, &mut work);
            }
        }
    }
    let mut used = BTreeSet::new();
    while let Some(n) = work.pop() {
        if !used.insert(n.clone()) {
            continue;
        }
        if let Some(m) = methods.iter().find(|m| m.name == n) {
            scan(&m.code, &mut work);
        }
        if let Some(event) = defs.events.get(&n) {
            for (_, t) in &event.fields {
                visit(t, &mut work);
            }
        }
        match defs.types.get(&n) {
            Some(Data::Struct(fields) | Data::TupleStruct(fields)) => {
                for (_, t) in fields {
                    visit(t, &mut work);
                }
            }
            Some(Data::Union(cases)) => {
                for t in cases.values().flatten() {
                    visit(t, &mut work);
                }
            }
            _ => {}
        }
    }
    defs.hidden = defs
        .types
        .keys()
        .chain(defs.events.keys())
        .filter(|name| !used.contains(*name))
        .cloned()
        .collect();
}
