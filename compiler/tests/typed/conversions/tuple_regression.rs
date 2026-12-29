//! Soroban tuples are VecObjects. The high word is a relative handle,
//! even when an unrelated fixed array makes private buffers worthwhile.
use rattle_soroban::{compile_for, OptimizationGoal};
use soroban_env_common::Tag;
use wasmi::{Caller, Engine, Instance, Linker, Module, Store};

fn word(n: u32) -> i64 {
    (i64::from(n) << 32) | Tag::U32Val as i64
}

fn index(n: i64) -> usize {
    assert_eq!(n as u32, Tag::U32Val as u32);
    (n as u64 >> 32) as usize
}

#[derive(Default)]
struct Objects {
    slots: Vec<(i64, Vec<i64>)>,
    edits: Vec<(&'static str, i64)>,
}

impl Objects {
    fn insert(&mut self, tag: Tag, values: Vec<i64>) -> i64 {
        // The guest's relative handle for table entry i is 2*i.
        let handle = ((self.slots.len() as i64) << 33) | tag as i64;
        self.slots.push((handle, values));
        handle
    }

    fn get(&self, handle: i64, tag: Tag) -> &[i64] {
        assert_eq!(handle as u32, tag as u32);
        let (expected, items) = &self.slots[(handle as u64 >> 33) as usize];
        assert_eq!(handle, *expected);
        items
    }

    fn input(&mut self, slot: usize, tag: Tag, items: &[u32]) -> i64 {
        *self = Self::default();
        for _ in 0..slot {
            self.insert(Tag::BytesObject, vec![]);
        }
        self.insert(tag, items.iter().copied().map(word).collect())
    }
}

fn guest(source: &str, goal: OptimizationGoal) -> (Store<Objects>, Instance) {
    let wasm = compile_for(&crate::contract(source), false, goal)
        .unwrap()
        .wasm;
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::<Objects>::new(&engine);
    linker
        .func_wrap("v", "g", |mut c: Caller<'_, Objects>, pos: i64, n: i64| {
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut bytes = vec![0; index(n) * 8];
            memory.read(&c, index(pos), &mut bytes).unwrap();
            let items = bytes
                .chunks_exact(8)
                .map(|chunk| i64::from_le_bytes(chunk.try_into().unwrap()))
                .collect();
            c.data_mut().insert(Tag::VecObject, items)
        })
        .unwrap();
    linker
        .func_wrap(
            "v",
            "h",
            |mut c: Caller<'_, Objects>, v: i64, pos: i64, n: i64| {
                let items = c.data().get(v, Tag::VecObject);
                if items.len() != index(n) {
                    return Err(wasmi::Error::new("Object/UnexpectedSize"));
                }
                let bytes: Vec<_> = items.iter().copied().flat_map(i64::to_le_bytes).collect();
                let memory = c.get_export("memory").unwrap().into_memory().unwrap();
                memory.write(&mut c, index(pos), &bytes).unwrap();
                Ok(Tag::Void as i64)
            },
        )
        .unwrap();
    linker
        .func_wrap("b", "3", |mut c: Caller<'_, Objects>, pos: i64, n: i64| {
            let memory = c.get_export("memory").unwrap().into_memory().unwrap();
            let mut bytes = vec![0; index(n)];
            memory.read(&c, index(pos), &mut bytes).unwrap();
            let items = bytes.into_iter().map(|b| word(u32::from(b))).collect();
            c.data_mut().insert(Tag::BytesObject, items)
        })
        .unwrap();
    linker
        .func_wrap("b", "4", |mut c: Caller<'_, Objects>| {
            c.data_mut().insert(Tag::BytesObject, vec![])
        })
        .unwrap();
    for (module, tag, len, get) in [
        ("v", Tag::VecObject, "3", "1"),
        ("b", Tag::BytesObject, "8", "6"),
    ] {
        linker
            .func_wrap(module, len, move |c: Caller<'_, Objects>, h: i64| {
                word(c.data().get(h, tag).len() as u32)
            })
            .unwrap();
        linker
            .func_wrap(
                module,
                get,
                move |c: Caller<'_, Objects>, h: i64, i: i64| {
                    c.data()
                        .get(h, tag)
                        .get(index(i))
                        .copied()
                        .ok_or_else(|| wasmi::Error::new("Object/IndexBounds"))
                },
            )
            .unwrap();
    }
    for (module, op, tag) in [
        ("v", "5", Tag::VecObject),
        ("v", "7", Tag::VecObject),
        ("b", "a", Tag::BytesObject),
    ] {
        linker
            .func_wrap(module, op, move |mut c: Caller<'_, Objects>, h: i64| {
                c.data_mut().edits.push((op, h));
                let mut items = c.data().get(h, tag).to_vec();
                if items.is_empty() {
                    return Err(wasmi::Error::new("Object/IndexBounds"));
                }
                items.remove(if op == "5" { 0 } else { items.len() - 1 });
                Ok(c.data_mut().insert(tag, items))
            })
            .unwrap();
    }
    linker
        .func_wrap("v", "6", |mut c: Caller<'_, Objects>, h: i64, x: i64| {
            c.data_mut().edits.push(("6", h));
            let mut items = c.data().get(h, Tag::VecObject).to_vec();
            items.push(x);
            c.data_mut().insert(Tag::VecObject, items)
        })
        .unwrap();
    let mut store = Store::new(&engine, Objects::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    (store, instance)
}

#[test]
fn tuple_handles_keep_raw_vector_operations() {
    let source = r"
        #[contract] pub fn size(v:(u32,u32,u32),x:u32)->u32 {
            let a=x.to_le_bytes(); host::vec_len(v) + a[0] as u32
        }
        #[contract] pub fn back(v:(u32,u32,u32),x:u32)->u32 {
            let a=x.to_le_bytes(); host::vec_len(host::vec_pop_back(v)) + a[0] as u32
        }
        #[contract] pub fn front(v:(u32,u32,u32),x:u32)->u32 {
            let a=x.to_le_bytes(); host::vec_len(host::vec_pop_front(v)) + a[0] as u32
        }
        #[contract] pub fn grow(v:(u32,u32,u32),x:u32)->u32 {
            let a=x.to_le_bytes(); host::vec_len(host::vec_push_back(v,x)) + a[0] as u32
        }
        #[contract] pub fn output(v:(u32,u32,u32),x:u32)->(u32,u32,u32,u32) {
            let a=x.to_le_bytes(); host::vec_push_back(v,a[0] as u32)
        }
        #[contract] pub fn standalone(e:Env,x:u32)->(u32,u32,u32) {
            let a=x.to_le_bytes(); host::vec_push_back(Vec::from_array(&e,[7u32,9]),a[0] as u32)
        }
    ";
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let (mut store, instance) = guest(source, goal);
        // Only the return annotation requests a tuple. There is no tuple
        // receiver to prevent a private descriptor escaping from the push.
        let standalone = instance
            .get_typed_func::<i64, i64>(&store, "standalone")
            .unwrap();
        let out = standalone.call(&mut store, word(0x1234_56ab)).unwrap();
        assert_eq!(
            store.data().get(out, Tag::VecObject),
            [7, 9, 0xab].map(word)
        );
        for slot in [0, 5] {
            for (name, edit, size) in [
                ("size", None, 3),
                ("back", Some("7"), 2),
                ("front", Some("5"), 2),
                ("grow", Some("6"), 4),
                ("output", Some("6"), 4),
            ] {
                let run = instance
                    .get_typed_func::<(i64, i64), i64>(&store, name)
                    .unwrap();
                let v = store.data_mut().input(slot, Tag::VecObject, &[7, 9, 11]);
                let out = run.call(&mut store, (v, word(0x1234_56ab))).unwrap();
                if name == "output" {
                    assert_eq!(
                        store.data().get(out, Tag::VecObject),
                        [7, 9, 11, 0xab].map(word)
                    );
                } else {
                    assert_eq!(out, word(size + 0xab), "{name} at slot {slot}");
                }
                assert_eq!(store.data().edits, edit.map(|op| (op, v)).as_slice());
                assert_eq!(store.data().get(v, Tag::VecObject), [7, 9, 11].map(word));
                let short = store.data_mut().input(slot, Tag::VecObject, &[7, 9]);
                let err = run.call(&mut store, (short, word(1))).unwrap_err();
                assert!(err.to_string().contains("UnexpectedSize"));
                assert!(store.data().edits.is_empty());
            }
        }
    }
}

#[test]
fn raw_byte_pop_keeps_host_index_failure() {
    let source = r"
        #[contract] pub fn pop(b:Bytes,x:u32)->u32 {
            let a=x.to_le_bytes(); host::bytes_len(host::bytes_pop(b)) + a[0] as u32
        }
        #[contract] pub fn empty(e:Env,x:u32)->u32 {
            let a=x.to_le_bytes(); host::bytes_len(host::bytes_pop(Bytes::new(&e))) + a[0] as u32
        }
    ";
    for goal in [OptimizationGoal::Cpu, OptimizationGoal::Memory] {
        let (mut store, instance) = guest(source, goal);
        let pop = instance
            .get_typed_func::<(i64, i64), i64>(&store, "pop")
            .unwrap();
        let empty = instance
            .get_typed_func::<i64, i64>(&store, "empty")
            .unwrap();
        for slot in [0, 5] {
            for input in [&[][..], &[0][..], &[1, 2, 255][..]] {
                let b = store.data_mut().input(slot, Tag::BytesObject, input);
                let out = pop.call(&mut store, (b, word(0x1207)));
                assert_eq!(store.data().edits, [("a", b)]);
                if input.is_empty() {
                    assert!(out.unwrap_err().to_string().contains("Object/IndexBounds"));
                } else {
                    assert_eq!(out.unwrap(), word(input.len() as u32 - 1 + 7));
                }
            }
        }
        *store.data_mut() = Objects::default();
        let err = empty.call(&mut store, word(1)).unwrap_err();
        assert!(err.to_string().contains("Object/IndexBounds"));
        assert_eq!(store.data().edits.len(), 1);
    }
}
