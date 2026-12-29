//! One body can implement several ABI names. Observe each Wasm export
//! independently, with all possible argument words and host failures.
use super::*;
use wasmparser::{ExternalKind, Parser, Payload};

fn redirect(bytes: &[u8], name: &str, from: usize, to: usize) -> Vec<u8> {
    let mut positions = vec![];
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::ExportSection(exports) = payload.unwrap() {
            for entry in exports.into_iter_with_offsets() {
                let (at, export) = entry.unwrap();
                if export.name == name {
                    assert_eq!(export.kind, ExternalKind::Func);
                    assert_eq!(export.index as usize, from);
                    assert!(name.len() < 128);
                    assert_eq!(bytes[at] as usize, name.len());
                    positions.push(at + 1 + name.len());
                }
            }
        }
    }
    // Kind byte 0 is a function. Change only its exported target.
    retarget(bytes, unique(positions.into_iter()), 0, from, to)
}

const CHOOSE: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub struct Choose;
#[contractimpl] impl Choose {
    pub fn pick(x:bool,a:u32,b:u32)->u32 reads {} { if x {a}else{b} }
    pub fn mirror(t:bool,first:u32,last:u32)->u32 reads {} { if t {first}else{last} }
    pub fn inverse(x:bool,a:u32,b:u32)->u32 reads {} { if x {b}else{a} }
}"#;

#[test]
fn each_export_keeps_its_spec_and_selects_the_right_body() {
    use stellar_xdr::ScSpecEntry;
    let bytes = artifact(CHOOSE);
    let module = Module::parse(&bytes);
    let primary = module.exports["pick"];
    assert_eq!(primary, module.exports["mirror"]);
    let inverse = module.exports["inverse"];
    assert_ne!(primary, inverse);
    let info = rattle_soroban::inspect_sdk_wasm(&bytes).unwrap();
    assert_eq!(info.specification.len(), 3);
    for item in &info.specification {
        let ScSpecEntry::FunctionV0(f) = item else {
            panic!("expected a function spec");
        };
        let name = f.name.0.to_utf8_string().unwrap();
        let expected = match name.as_str() {
            "pick" | "inverse" => ["x", "a", "b"],
            "mirror" => ["t", "first", "last"],
            _ => panic!("unexpected export {name}"),
        };
        assert_eq!(info.functions[&name], 3);
        assert_eq!(f.inputs.len(), expected.len());
        for (actual, expected) in f.inputs.iter().zip(expected) {
            assert_eq!(actual.name.as_slice(), expected.as_bytes());
        }
    }
    let args = ["flag", "a", "b"].map(|x| BV::new_const(x, 64));
    let [x, a, b] = &args;
    let valid = Bool::and(&[
        x.bvule(word(1)),
        a.extract(31, 0).eq(u32v(4)),
        b.extract(31, 0).eq(u32v(4)),
    ]);
    let wrong = |m: &Module<'_>, name: &str| {
        let (left, right) = if name == "inverse" { (b, a) } else { (a, b) };
        inequivalence(
            m.run(name, &args),
            Outcome {
                word: x.eq(word(1)).ite(left, right),
                trap: valid.not(),
            },
        )
    };
    for name in ["pick", "mirror", "inverse"] {
        unsat(name, wrong(&module, name));
    }
    let other = redirect(&bytes, "mirror", primary, inverse);
    let mutant = Module::parse(&other);
    unsat(
        "original still selects its own body",
        wrong(&mutant, "pick"),
    );
    let values = witness(wrong(&mutant, "mirror"), valid.clone(), &args);
    assert_ne!(
        replay(&bytes, "mirror", &values),
        replay(&other, "mirror", &values)
    );
    assert_eq!(
        replay(&bytes, "pick", &values),
        replay(&other, "pick", &values)
    );

    // A body mutation, unlike an export mutation, affects both names.
    let at = body(&module, primary)
        .into_iter()
        .rev()
        .find_map(|(op, offset)| matches!(op, Op::LocalGet { local_index: 1 }).then_some(offset))
        .unwrap();
    let changed = retarget(&bytes, at, 0x20, 1, 2);
    let mutant = Module::parse(&changed);
    let both = Bool::and(&[wrong(&mutant, "pick"), wrong(&mutant, "mirror")]);
    let values = witness(both, valid, &args);
    for name in ["pick", "mirror"] {
        assert_ne!(
            replay(&bytes, name, &values),
            replay(&changed, name, &values)
        );
    }
}

#[test]
fn shared_entry_names_keep_authorization_and_storage_class_in_order() {
    let source = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub struct Prices;
#[contractimpl] impl Prices {
    pub fn post(e:Env,who:Address,value:u32)->u32
        requires_auth { who } modifies { instance[who] }
    { who.require_auth();e.storage().instance().set(&who,&value);value }
    pub fn publish(e:Env,who:Address,value:u32)->u32
        requires_auth { who } modifies { instance[who] }
    { who.require_auth();e.storage().instance().set(&who,&value);value }
    pub fn cache(e:Env,who:Address,value:u32)->u32
        requires_auth { who } modifies { temporary[who] }
    { who.require_auth();e.storage().temporary().set(&who,&value);value }
}"#;
    let bytes = artifact(source);
    let imports = [("a", "0", 1), ("l", "_", 3)];
    let m = Module::with_imports(&bytes, &imports);
    assert_eq!(m.exports["post"], m.exports["publish"]);
    assert_ne!(m.exports["post"], m.exports["cache"]);
    let args = ["who", "value"].map(|x| BV::new_const(x, 64));
    let [who, value] = &args;
    let auth = Bool::new_const("auth trap");
    let write = Bool::new_const("write trap");
    let valid = Bool::and(&[
        who.extract(31, 0).eq(u32v(77)),
        value.extract(31, 0).eq(u32v(4)),
    ]);
    let approved = Bool::and(&[valid.clone(), auth.not()]);
    let wrong = |module: &Module<'_>, name: &str| {
        let (result, events) = module.scripted(
            name,
            &args,
            &[
                Reply {
                    import: 0,
                    word: word(2),
                    trap: auth.clone(),
                },
                Reply {
                    import: 1,
                    word: word(2),
                    trap: write.clone(),
                },
            ],
        );
        let domain = if name == "cache" { 0 } else { 2 };
        Bool::or(&[
            mismatch(&events[0], &valid, std::slice::from_ref(who)),
            mismatch(
                &events[1],
                &approved,
                &[who.clone(), value.clone(), word(domain)],
            ),
            inequivalence(
                result,
                Outcome {
                    word: value.clone(),
                    trap: Bool::or(&[approved.not(), write.clone()]),
                },
            ),
        ])
    };
    for name in ["post", "publish", "cache"] {
        unsat(name, wrong(&m, name));
    }
    let changed = redirect(&bytes, "publish", m.exports["publish"], m.exports["cache"]);
    let mutant = Module::with_imports(&changed, &imports);
    unsat("unchanged storage name", wrong(&mutant, "post"));
    let requested = Bool::and(&[approved.clone(), write.not(), wrong(&mutant, "publish")]);
    assert_eq!(solver_for(requested).check(), SatResult::Sat);
}

#[test]
fn a_call_to_a_shared_export_reaches_the_right_body_after_compaction() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn alpha()->u32 reads {} {42}
#[contract] pub fn beta()->u32 reads {} {42}
#[contract] pub fn gamma()->u32 reads {} {7}
#[contract] pub fn choose(x:bool)->u32 reads {} {if x {beta()} else {gamma()}}
"#,
    );
    let module = Module::parse(&bytes);
    let shared = module.exports["alpha"];
    let other = module.exports["gamma"];
    assert_eq!(shared, module.exports["beta"]);
    assert_ne!(shared, other);
    let at = unique(
        body(&module, module.exports["choose"])
            .into_iter()
            .filter_map(|(op, pc)| match op {
                Op::Call { function_index } if function_index as usize == shared => Some(pc),
                _ => None,
            }),
    );
    let flag = BV::new_const("select_alias", 64);
    let input = [flag.clone()];
    let valid = flag.bvule(word(1));
    let wrong = |m: &Module<'_>| {
        inequivalence(
            m.run("choose", &input),
            Outcome {
                word: flag
                    .eq(word(1))
                    .ite(&word((42 << 32) | 4), &word((7 << 32) | 4)),
                trap: valid.not(),
            },
        )
    };
    unsat(
        "relocated call and argument validation select the shared function",
        wrong(&module),
    );
    let changed = retarget(&bytes, at, 0x10, shared, other);
    let sample = witness(wrong(&Module::parse(&changed)), valid, &input);
    assert_eq!(sample, [1]);
    assert_eq!(replay(&bytes, "choose", &sample), (42 << 32) | 4);
    assert_eq!(replay(&changed, "choose", &sample), (7 << 32) | 4);
}
