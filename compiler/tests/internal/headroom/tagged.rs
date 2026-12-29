//! Run the unmodified verified-codec shape through both decoder replay
//! and Wasmi. The stub host transfers the actual XDR representation of
//! the tested values to and from the guest's linear memory.
use super::{contract, encode, lift, Helper};
use stellar_xdr::{
    AccountId, Int128Parts, Limits, MuxedEd25519Account, PublicKey, ReadXdr, ScAddress, ScVal,
    Uint256, WriteXdr,
};
use wasmi::{Caller, Engine, Linker, Module, Store, TrapCode};

const LIMIT: i128 = 1 << 55;
const LEFT: i64 = (1 << 32) | 69;
const RIGHT: i64 = (3 << 32) | 69;
const BOXED: i64 = (5 << 32) | 69;
const SERIALIZED: i64 = (7 << 32) | 72;
const WRITTEN: i64 = (9 << 32) | 72;
const ACCOUNT: i64 = (11 << 32) | 78;
const OTHER: i64 = (13 << 32) | 78;
const PLAIN: i64 = (15 << 32) | 77;
const ID: i64 = (17 << 32) | 64;

fn encode_word(n: i128, handle: i64) -> i64 {
    if (-LIMIT..LIMIT).contains(&n) {
        ((n as i64) << 8) | 11
    } else {
        handle
    }
}

fn size(word: i64) -> usize {
    assert_eq!(word as u32, 4);
    (word as u64 >> 32) as usize
}

#[derive(Default)]
struct State {
    x: i128,
    y: i128,
    reads: usize,
    bytes: Vec<u8>,
    result: Option<i128>,
    identifier: Option<u64>,
}

fn codec(engine: &Engine) -> Linker<State> {
    let mut linker = Linker::new(engine);
    linker
        .func_wrap("b", "_", |mut c: Caller<'_, State>, h: i64| {
            let value = match h {
                ACCOUNT | OTHER => ScVal::Address(ScAddress::MuxedAccount(MuxedEd25519Account {
                    id: if h == ACCOUNT {
                        c.data().x as u64
                    } else {
                        c.data().y as u64
                    },
                    ed25519: Uint256([0x73; 32]),
                })),
                LEFT | RIGHT => {
                    let n = if h == LEFT { c.data().x } else { c.data().y };
                    assert_eq!(encode_word(n, h), h);
                    ScVal::I128(Int128Parts {
                        hi: (n >> 64) as i64,
                        lo: n as u64,
                    })
                }
                _ => panic!("invalid i128 handle {h}"),
            };
            c.data_mut().reads += 1;
            c.data_mut().bytes = value.to_xdr(Limits::none()).unwrap();
            SERIALIZED
        })
        .unwrap();
    linker
        .func_wrap(
            "b",
            "1",
            |mut c: Caller<'_, State>, h: i64, off: i64, ptr: i64, len: i64| {
                assert_eq!(h, SERIALIZED);
                let start = size(off);
                let bytes = c.data().bytes[start..start + size(len)].to_vec();
                let mem = c.get_export("memory").unwrap().into_memory().unwrap();
                mem.write(&mut c, size(ptr), &bytes).unwrap();
                2i64
            },
        )
        .unwrap();
    linker
        .func_wrap("b", "3", |mut c: Caller<'_, State>, ptr: i64, len: i64| {
            assert!(matches!(size(len), 12 | 20 | 44));
            let mut bytes = vec![0; size(len)];
            let mem = c.get_export("memory").unwrap().into_memory().unwrap();
            mem.read(&c, size(ptr), &mut bytes).unwrap();
            c.data_mut().bytes = bytes;
            WRITTEN
        })
        .unwrap();
    linker
        .func_wrap("b", "0", |mut c: Caller<'_, State>, h: i64| {
            assert_eq!(h, WRITTEN);
            let parts = match ScVal::from_xdr(&c.data().bytes, Limits::none()).unwrap() {
                ScVal::I128(parts) => parts,
                ScVal::U64(n) => {
                    assert!(n >= 1 << 56);
                    c.data_mut().identifier = Some(n);
                    return ID;
                }
                ScVal::Address(ScAddress::Account(AccountId(PublicKey::PublicKeyTypeEd25519(
                    k,
                )))) => {
                    assert_eq!(k, Uint256([0x73; 32]));
                    return PLAIN;
                }
                _ => panic!("wrong XDR arm"),
            };
            let value = (i128::from(parts.hi) << 64) | i128::from(parts.lo);
            assert_eq!(encode_word(value, BOXED), BOXED);
            assert!(c.data_mut().result.replace(value).is_none());
            BOXED
        })
        .unwrap();
    linker
}

#[test]
fn id_before_address_and_a_different_handle_after_address_do_not_read_stale_bytes() {
    let p = crate::soroban::build(contract::SOURCE).unwrap();
    let (wasm, _) = encode(&p).unwrap();
    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let linker = codec(&engine);
    for n in [
        0u64,
        1,
        (1 << 56) - 1,
        1 << 56,
        0x0102_0304_0506_0708,
        u64::MAX,
    ] {
        let mut store = Store::new(
            &engine,
            State {
                x: n.into(),
                y: (!n).into(),
                ..State::default()
            },
        );
        let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
        let id = instance
            .get_typed_func::<i64, i64>(&store, "identifier")
            .unwrap();
        let address = instance
            .get_typed_func::<i64, i64>(&store, "destination")
            .unwrap();
        assert_eq!(id.call(&mut store, PLAIN).unwrap(), 2);
        assert_eq!(address.call(&mut store, PLAIN).unwrap(), PLAIN);
        assert_eq!(store.data().reads, 0);
        for (input, value, expected_reads) in [
            (ACCOUNT, n, 1),
            (ACCOUNT, n, 2),
            (OTHER, !n, 3),
            (ACCOUNT, n, 3),
        ] {
            if expected_reads == 2 {
                assert_eq!(address.call(&mut store, ACCOUNT).unwrap(), PLAIN);
            }
            let result = id.call(&mut store, input).unwrap();
            if value < 1 << 56 {
                assert_eq!(result as u64, (value << 8) | 6);
            } else {
                assert_eq!(result, ID);
                assert_eq!(store.data_mut().identifier.take(), Some(value));
            }
            assert_eq!(store.data().reads, expected_reads);
        }
    }
}

#[test]
fn signed_tag_boundaries_promote_without_wrapping_and_unbox_on_cancellation() {
    let mut program = crate::soroban::build(contract::SOURCE).unwrap();
    let original = program
        .methods
        .iter()
        .map(|m| m.code.clone())
        .collect::<Vec<_>>();
    let (wasm, layout) = encode(&program).unwrap();
    assert_eq!(layout.imports, 4);
    assert!(layout
        .helpers
        .iter()
        .any(|h| matches!(h, Helper::Headroom(_))));
    lift::decode(&mut program, &wasm).unwrap();
    for (m, code) in program.methods.iter().zip(original) {
        assert_eq!(m.code, code, "{}", m.name);
    }

    let engine = Engine::default();
    let module = Module::new(&engine, &wasm[..]).unwrap();
    let linker = codec(&engine);
    let edges = [
        i128::MIN,
        i128::MIN + 1,
        -LIMIT - 1,
        -LIMIT,
        -LIMIT + 1,
        -1,
        0,
        1,
        LIMIT - 2,
        LIMIT - 1,
        LIMIT,
        LIMIT + 1,
        i128::MAX - 1,
        i128::MAX,
    ];
    for x in edges {
        for y in edges {
            let args = (encode_word(x, LEFT), encode_word(y, RIGHT));
            for (name, expected) in [
                ("add", x.checked_add(y)),
                ("subtract", x.checked_sub(y)),
                ("less", Some(i128::from(x < y))),
                ("at_most", Some(i128::from(x <= y))),
                ("greater", Some(i128::from(x > y))),
                ("at_least", Some(i128::from(x >= y))),
                ("equal", Some(i128::from(x == y))),
                ("different", Some(i128::from(x != y))),
                (
                    "capacity",
                    i128::MAX.checked_sub(y).map(|n| i128::from(x <= n)),
                ),
            ] {
                let mut store = Store::new(
                    &engine,
                    State {
                        x,
                        y,
                        ..State::default()
                    },
                );
                // A contract frame gets a fresh VM even when the same
                // relative handles now refer to different values.
                let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
                let run = instance
                    .get_typed_func::<(i64, i64), i64>(&store, name)
                    .unwrap();
                let got = run.call(&mut store, args);
                let want = expected.map(|n| {
                    if matches!(name, "add" | "subtract") {
                        encode_word(n, BOXED)
                    } else {
                        n as i64
                    }
                });
                if let Err(trap) = &got {
                    assert_eq!(trap.as_trap_code(), Some(TrapCode::UnreachableCodeReached));
                }
                let raw = got.ok();
                assert_eq!(raw, want, "{name}({x}, {y})");
                let boxed = expected.filter(|_| want == Some(BOXED));
                assert_eq!(store.data().result, boxed, "{name}({x}, {y})");
                let inputs = usize::from(args.0 == LEFT) + usize::from(args.1 == RIGHT);
                assert!(store.data().reads <= inputs);
                if matches!(name, "add" | "subtract") {
                    assert_eq!(store.data().reads, inputs);
                }
            }
        }
    }
}
