use super::*;

fn host_method(name: &str, arg: Ty, ret: Ty) -> Helper {
    Helper::Typed(Call {
        op: Op::Host(name.into()),
        args: vec![arg],
        ret,
    })
}

fn literal(bytes: &[u8], ret: Ty) -> Helper {
    Helper::Typed(Call {
        op: Op::Data(bytes.to_vec()),
        args: vec![],
        ret,
    })
}

fn candidates() -> Vec<Helper> {
    vec![
        Helper::Pack(Ty::I128),
        Helper::Word(Ty::I128, 0),
        Helper::Word(Ty::I128, 1),
        host_method(
            "get_id_from_muxed_address",
            Ty::MuxedAddress,
            Ty::Option(Box::new(Ty::U64)),
        ),
        host_method(
            "get_address_from_muxed_address",
            Ty::MuxedAddress,
            Ty::Address,
        ),
        literal(b"hello", Ty::String),
    ]
}

// Derive import indices from the ordinary adapters just as the first
// encoding pass does. A coincidentally identical helper index is not an import.
fn ordinary(helpers: Vec<Helper>) -> (Pool, Layout, Vec<Adapter>) {
    let defs = Defs::default();
    let mut pool = Pool::default();
    let mut layout = Layout::default();
    for helper in helpers {
        layout.intern(helper);
    }
    let mut adapters = vec![];
    while let Some(helper) = layout.helpers.get(adapters.len()).cloned() {
        let argc = helper.argc() as u32;
        let mut body = Body::new(&mut pool, &mut layout, &defs, argc);
        match &helper {
            Helper::Pack(t) => body.pack_words(t),
            Helper::Word(t, part) => body.unpack_word(t, *part),
            Helper::Typed(c) => body.adapter(c),
            _ => unreachable!(),
        }
        adapters.push(body.finish(argc));
    }
    (pool, layout, adapters)
}

#[test]
fn sharing_requires_every_import_and_no_handle_observer() {
    for omitted in 0..REPLACED.len() {
        let mut helpers = candidates();
        helpers.remove(omitted);
        let (pool, layout, bodies) = ordinary(helpers);
        assert!(!eligible(&pool, &layout, &bodies, &[], 8));
    }
    let (pool, layout, bodies) = ordinary(candidates());
    let mut spaces = [linear::Space::default(), linear::Space::default()];
    assert!(eligible(&pool, &layout, &bodies, &spaces, 8));
    spaces[1].observes_handles = true;
    assert!(!eligible(&pool, &layout, &bodies, &spaces, 8));
}

#[test]
fn literal_padding_and_the_full_muxed_cache_must_fit() {
    let mut helpers = candidates();
    helpers.extend([
        literal(b"", Ty::String),
        literal(b"abcd", Ty::String),
        literal(b"other", Ty::Bytes),
    ]);
    let (pool, layout, bodies) = ordinary(helpers);
    // Three ScVal headers, then 8, 0 and 8 bytes allowing alignment. The
    // existing Bytes literal stays in the original data budget.
    let limit = 65536 - BUFFER - 3 * 8 - 8 - 8;
    assert!(eligible(&pool, &layout, &bodies, &[], limit));
    assert!(!eligible(&pool, &layout, &bodies, &[], limit + 1));
}

#[test]
fn sharing_preserves_non_adapter_uses_and_disambiguates_helper_calls() {
    let mut helpers = candidates();
    helpers.push(Helper::Typed(Call {
        op: Op::Literal(i128::MAX.to_string()),
        args: vec![],
        ret: Ty::I128,
    }));
    let (pool, layout, bodies) = ordinary(helpers);
    assert!(!eligible(&pool, &layout, &bodies, &[], 8));

    let (mut pool, mut layout, mut bodies) = ordinary(candidates());
    assert_eq!(pool.hosts[0], "obj_from_i128_pieces");
    let defs = Defs::default();
    layout.intern(Helper::Typed(Call {
        op: Op::Arithmetic("+".into()),
        args: vec![Ty::I128; 2],
        ret: Ty::I128,
    }));
    let mut body = Body::new(&mut pool, &mut layout, &defs, 2);
    body.ops(&[G(0), G(1)]);
    body.invoke(Helper::Pack(Ty::I128));
    bodies.push(body.finish(2));
    assert!(eligible(&pool, &layout, &bodies, &[], 8));
    // Removing the relocation now denotes an unhandled direct import.
    bodies.last_mut().unwrap().checks.clear();
    assert!(!eligible(&pool, &layout, &bodies, &[], 8));
}

#[test]
fn a_reused_import_must_match_the_exact_limb_or_sdk_adapter() {
    let (pool, mut layout, bodies) = ordinary(candidates());
    let id = "get_id_from_muxed_address";
    let address = "get_address_from_muxed_address";
    for (index, other) in [
        (0, Helper::Pack(Ty::U128)),
        (1, Helper::Word(Ty::I128, 1)),
        (2, Helper::Word(Ty::I128, 0)),
        (
            3,
            host_method(id, Ty::Address, Ty::Option(Box::new(Ty::U64))),
        ),
        (
            3,
            host_method(id, Ty::MuxedAddress, Ty::Option(Box::new(Ty::I64))),
        ),
        (3, host_method(id, Ty::MuxedAddress, Ty::U64)),
        (4, host_method(address, Ty::Address, Ty::Address)),
        (4, host_method(address, Ty::MuxedAddress, Ty::Val)),
        (5, literal(b"hello", Ty::Bytes)),
        (
            5,
            host_method("string_new_from_linear_memory", Ty::U32, Ty::String),
        ),
    ] {
        let saved = std::mem::replace(&mut layout.helpers[index], other);
        assert!(!eligible(&pool, &layout, &bodies, &[], 8), "helper {index}");
        layout.helpers[index] = saved;
    }
    assert!(eligible(&pool, &layout, &bodies, &[], 8));
}
