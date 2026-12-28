//! Run the emitted adapter with just the three SDK byte transfers. Check
//! full U32Val arguments, the initialized range and copy order separately
//! from the symbolic model, including when the region crosses Wasm pages.
use crate::{compile_unverified, contract};
use soroban_env_common::Tag;
use wasmi::{Caller, Engine, Linker, Module, Store};

const DEST: i64 = (1 << 32) | Tag::BytesObject as i64;
const SOURCE: i64 = (3 << 32) | Tag::BytesObject as i64;
const UPDATED: i64 = (5 << 32) | Tag::BytesObject as i64;
fn word(n: u32) -> i64 {
    (i64::from(n) << 32) | Tag::U32Val as i64
}
fn index(w: i64) -> usize {
    assert_eq!(w as u32, Tag::U32Val as u32);
    (w as u64 >> 32) as usize
}

#[derive(Default)]
struct Host {
    bytes: Vec<u8>,
    offset: u32,
    address: Option<i64>,
    writes: u32,
}

fn expose(mut caller: Caller<'_, Host>, handle: i64, start: i64, address: i64, len: i64) -> i64 {
    assert_eq!((handle, start), (SOURCE, word(0)));
    assert_eq!(index(len), caller.data().bytes.len());
    assert!(caller.data_mut().address.replace(address).is_none());
    let bytes = caller.data().bytes.clone();
    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
    memory.write(&mut caller, index(address), &bytes).unwrap();
    Tag::Void as i64
}

fn apply(
    mut caller: Caller<'_, Host>,
    handle: i64,
    offset: i64,
    address: i64,
    len: i64,
) -> Result<i64, wasmi::Error> {
    assert_eq!((handle, offset), (DEST, word(caller.data().offset)));
    assert_eq!(caller.data_mut().address.take(), Some(address));
    let mut copied = vec![0; index(len)];
    let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
    memory.read(&caller, index(address), &mut copied).unwrap();
    assert_eq!(copied, caller.data().bytes);
    caller.data_mut().writes += 1;
    caller
        .data()
        .offset
        .checked_add(index(len) as u32)
        .ok_or_else(|| wasmi::Error::new("host copy overflow"))?;
    Ok(UPDATED)
}

#[test]
fn dynamic_transfer_reuses_memory_and_leaves_static_data_unchanged() {
    let source = contract(
        r#"
        #[contractimpl] impl Test {
            pub fn write(dst:Bytes, i:u32, src:Bytes) -> Bytes {
                let patch = src.to_alloc_vec();
                let mut out=dst;
                out.copy_from_slice(i,&patch);
                out
            }
            pub fn seed(dst:Bytes) -> Bytes {
                let mut out=dst;
                out.copy_from_slice(0,b"keep static");
                out
            }
        }"#,
    );
    let wasm = compile_unverified(&source).unwrap().wasm;
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap("b", "8", |caller: Caller<'_, Host>, handle: i64| {
            assert_eq!(handle, SOURCE);
            word(caller.data().bytes.len() as u32)
        })
        .unwrap();
    linker.func_wrap("b", "1", expose).unwrap();
    linker.func_wrap("b", "2", apply).unwrap();
    let mut store = Store::new(&engine, Host::default());
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let write = instance
        .get_typed_func::<(i64, i64, i64), i64>(&store, "write")
        .unwrap();
    let memory = instance.get_memory(&store, "memory").unwrap();
    let initial = memory.data(&store).len();
    assert_eq!(&memory.data(&store)[..11], b"keep static");
    let mut high = initial;
    for (i, n) in [
        (7, 0usize),
        (1, 3),
        (0, initial),
        (7, initial * 2 + 43),
        (11, initial * 2 + 43),
        (0, 2),
        (u32::MAX, 1),
    ] {
        let state = store.data_mut();
        state.bytes = (0..n).map(|j| (j as u8).wrapping_add(i as u8)).collect();
        state.offset = i;
        state.writes = 0;
        let result = write.call(&mut store, (DEST, word(i), SOURCE));
        if i == u32::MAX {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("host copy overflow"));
        } else {
            assert_eq!(result.unwrap(), UPDATED);
        }
        assert_eq!(store.data().writes, 1);
        assert_eq!(&memory.data(&store)[..11], b"keep static");
        high = high.max((n + 11).div_ceil(65536) * 65536);
        assert_eq!(memory.data(&store).len(), high);
    }
}
