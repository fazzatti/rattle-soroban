//! A collection handle does not certify the types of its elements.
//! Compare checked and unchecked, fallible and trapping SDK reads on
//! the same symbolic host state and the same arbitrary argument words.
use super::*;

const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,IntoVal,Map,Val,Vec};
#[contract] pub struct Kernel;
#[contractimpl] impl Kernel {
    pub fn vec_get(v:Vec<u32>, k:u32)->Option<u32> reads {} { v.get(k) }
    pub fn map_get(m:Map<u32,u32>, k:u32)->Option<u32> reads {} { m.get(k) }
    pub fn vec_at(v:Vec<u32>, k:u32)->u32 reads {} { v.get_unchecked(k) }
    pub fn map_at(m:Map<u32,u32>, k:u32)->u32 reads {} { m.get_unchecked(k) }
    pub fn vec_try(e:Env, v:Vec<u32>, k:u32)->Val reads {} {
        if let Ok(value) = v.try_get(k) { value.into_val(&e) } else { Val::FALSE.to_val() }
    }
    pub fn map_try(e:Env, m:Map<u32,u32>, k:u32)->Val reads {} {
        if let Ok(value) = m.try_get(k) { value.into_val(&e) } else { Val::FALSE.to_val() }
    }
    pub fn vec_try_at(e:Env, v:Vec<u32>, k:u32)->Val reads {} {
        if let Ok(value) = v.try_get_unchecked(k) { value.into_val(&e) } else { Val::FALSE.to_val() }
    }
    pub fn map_try_at(e:Env, m:Map<u32,u32>, k:u32)->Val reads {} {
        if let Ok(value) = m.try_get_unchecked(k) { value.into_val(&e) } else { Val::FALSE.to_val() }
    }
}"#;

// The script describes the SDK interface independently of the guest.
// A host lookup can itself fail even when the key exists. Given a
// successful lookup, only its selected element needs to have the u32 tag.
struct Observation {
    reply: wasm::Reply,
    enabled: Bool,
    args: Vec<BV>,
    packed: Option<[BV; 2]>,
}

#[derive(Default)]
struct Trace(Vec<Observation>);

impl Trace {
    fn call(&mut self, enabled: &Bool, import: usize, args: Vec<BV>, value: BV) -> Bool {
        let trap = Bool::new_const(format!("host_failure_{}", self.0.len()));
        self.0.push(Observation {
            reply: wasm::Reply {
                import,
                word: value,
                trap: trap.clone(),
            },
            enabled: enabled.clone(),
            args,
            packed: None,
        });
        Bool::and(&[enabled.clone(), trap.not()])
    }
    // try_get carries its result as [ok, payload], including None
    // (Void) for a successful missing lookup on the checked path.
    fn pack(&mut self, enabled: &Bool, object: &BV, status: BV, value: BV) -> Bool {
        let success = self.call(
            enabled,
            4,
            vec![word(4), word((2 << 32) | 4)],
            object.clone(),
        );
        self.0.last_mut().unwrap().packed = Some([status, value]);
        success
    }
    fn compare(self, module: &Module<'_>, name: &str, args: &[BV], expected: Outcome) -> Bool {
        let (replies, calls): (Vec<_>, Vec<_>) = self
            .0
            .into_iter()
            .map(|o| (o.reply, (o.enabled, o.args, o.packed)))
            .unzip();
        let (actual, events) = module.scripted(name, args, &replies);
        let mut checks = vec![inequivalence(actual, expected)];
        for (event, (enabled, args, packed)) in events.iter().zip(calls) {
            checks.push(ledger::mismatch(event, &enabled, &args));
            if let Some([ok, payload]) = packed {
                checks.push(Bool::and(&[
                    enabled,
                    Bool::or(&[event.word_at(0).ne(ok), event.word_at(8).ne(payload)]),
                ]));
            }
        }
        Bool::or(&checks)
    }
}

fn read(module: &Module<'_>, name: &str, vector: bool, checked: bool, fallible: bool) -> Bool {
    let handle = BV::new_const("collection", 64);
    let key = BV::new_const("key", 64);
    let element = BV::new_const("element", 64);
    let length = BV::new_const("length", 32);
    let present = if vector {
        key.extract(63, 32).bvult(&length)
    } else {
        Bool::new_const("present")
    };
    let valid = Bool::and(&[
        handle.extract(31, 0).eq(u32v(if vector { 75 } else { 76 })),
        key.extract(31, 0).eq(u32v(4)),
    ]);
    let mut trace = Trace::default();
    let args = [handle.clone(), key];
    let probe = if !checked {
        valid.clone()
    } else if vector {
        trace.call(&valid, 0, vec![handle], length.concat(u32v(4)))
    } else {
        trace.call(&valid, 2, args.to_vec(), flag(present.clone(), 64))
    };
    let get = if checked {
        Bool::and(&[probe.clone(), present.clone()])
    } else {
        probe.clone()
    };
    let loaded = trace.call(
        &get,
        if vector { 1 } else { 3 },
        args.to_vec(),
        element.clone(),
    );
    let absent = Bool::and(&[probe, present.not(), Bool::from_bool(checked)]);
    let typed = element.extract(31, 0).eq(u32v(4));
    let value = absent.ite(&word(2), &element);
    let expected = if fallible {
        let ok = Bool::or(&[absent.clone(), typed.clone()]);
        let pair = BV::new_const("pair", 32).concat(u32v(75));
        let data = trace.pack(&loaded, &pair, flag(typed, 64), element);
        let ready = if checked {
            let empty = trace.pack(&absent, &pair, word(1), word(2));
            Bool::or(&[data, empty])
        } else {
            data
        };
        let test = trace.call(&ready, 1, vec![pair.clone(), word(4)], flag(ok.clone(), 64));
        trace.call(
            &Bool::and(&[test, ok.clone()]),
            1,
            vec![pair, word((1 << 32) | 4)],
            value.clone(),
        );
        let trap = Bool::or(&[
            valid.not(),
            Bool::or(
                &trace
                    .0
                    .iter()
                    .map(|o| Bool::and(&[o.enabled.clone(), o.reply.trap.clone()]))
                    .collect::<Vec<_>>(),
            ),
        ]);
        Outcome {
            word: ok.ite(&value, &word(0)),
            trap,
        }
    } else {
        let success = Bool::or(&[absent, Bool::and(&[loaded, typed])]);
        Outcome {
            word: value,
            trap: success.not(),
        }
    };
    trace.compare(module, name, &args, expected)
}

fn kernel(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("v", "3", 1),
            ("v", "1", 2),
            ("m", "4", 2),
            ("m", "1", 2),
            ("v", "g", 2),
        ],
    )
}

#[test]
fn typed_reads_match_the_sdk_on_every_selected_word() {
    let bytes = artifact(SOURCE);
    let module = kernel(&bytes);
    for (kind, vector) in [("vec", true), ("map", false)] {
        for (method, checked, fallible) in [
            ("get", true, false),
            ("at", false, false),
            ("try", true, true),
            ("try_at", false, true),
        ] {
            let name = format!("{kind}_{method}");
            unsat(&name, read(&module, &name, vector, checked, fallible));
        }
    }
}

// Holding the result constant is not enough. The contract must also ask
// the host for the element the caller selected.
#[test]
fn a_constant_index_is_distinguishable_even_with_identical_host_replies() {
    let wrong = SOURCE
        .replace("v.get(k)", "v.get(0u32)")
        .replace("m.try_get_unchecked(k)", "m.try_get_unchecked(0u32)");
    let bytes = artifact(&wrong);
    let module = kernel(&bytes);
    for (name, vector, checked, fallible) in [
        ("vec_get", true, true, false),
        ("map_try_at", false, false, true),
    ] {
        let solver = solver_for(read(&module, name, vector, checked, fallible));
        assert_eq!(solver.check(), SatResult::Sat, "{name}");
        let key = solver
            .get_model()
            .unwrap()
            .eval(&BV::new_const("key", 64), true)
            .unwrap();
        assert_ne!(key.as_u64().unwrap() >> 32, 0);
    }
}

const POSITIONAL: &str = r#"#![dialect(Rust)]
#![soroban]
#[contract] pub fn selected(m:Map<u32,u32>,i:u32,needle:u32)->bool
    reads { }
{
    let key=host::map_key_by_pos(m,i);
    let value=host::map_val_by_pos(m,i);
    key==needle && value>0
}"#;

fn positional(bytes: &[u8]) -> Bool {
    // Position bounds and object resolution belong to the host. Either
    // call can trap. Model the two returned words independently, so
    // no map membership or sorted-key axiom can hide a tag mismatch.
    let module = Module::with_imports(bytes, &[("m", "5", 2), ("m", "6", 2)]);
    let handle = BV::new_const("map_handle", 64);
    let index = BV::new_const("position", 64);
    let needle = BV::new_const("needle", 64);
    let key = BV::new_const("key_reply", 64);
    let value = BV::new_const("value_reply", 64);
    let u32_word = |v: &BV| v.extract(31, 0).eq(u32v(4));
    let valid = Bool::and(&[
        handle.extract(31, 0).eq(u32v(76)),
        u32_word(&index),
        u32_word(&needle),
    ]);
    let mut trace = Trace::default();
    let selected = vec![handle.clone(), index.clone()];
    let got_key = trace.call(&valid, 0, selected.clone(), key.clone());
    let typed_key = Bool::and(&[got_key, u32_word(&key)]);
    let got_value = trace.call(&typed_key, 1, selected, value.clone());
    let returns = Bool::and(&[got_value, u32_word(&value)]);
    let matches = Bool::and(&[
        key.extract(63, 32).eq(needle.extract(63, 32)),
        value.extract(63, 32).ne(u32v(0)),
    ]);
    trace.compare(
        &module,
        "selected",
        &[handle, index, needle],
        Outcome {
            word: flag(matches, 64),
            trap: returns.not(),
        },
    )
}

#[test]
fn both_positional_map_reads_share_the_selected_index_and_check_each_tag() {
    unsat("positional map lookup", positional(&artifact(POSITIONAL)));
    for call in ["map_key_by_pos", "map_val_by_pos"] {
        let changed = POSITIONAL.replace(&format!("{call}(m,i)"), &format!("{call}(m,0u32)"));
        assert_ne!(changed, POSITIONAL);
        let solver = solver_for(positional(&artifact(&changed)));
        assert_eq!(solver.check(), SatResult::Sat, "{call}");
        let index = solver
            .get_model()
            .unwrap()
            .eval(&BV::new_const("position", 64), true)
            .unwrap();
        assert_ne!(index.as_u64().unwrap() >> 32, 0);
    }
}

#[path = "lazy_reads/byte_words.rs"]
mod byte_words;
