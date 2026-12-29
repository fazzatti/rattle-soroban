use crate::{error, model, rejected};

#[test]
fn reverse_try_iterator_observes_each_original_vector_word() {
    let body = r#"
        use soroban_sdk::iter::UnwrappedEnumerable;
        #[contractimpl] impl Test {
            pub fn reverse(e: Env) -> u32
            reads {} ensures { result == 19 } {
                let v = Vec::from_array(&e, [3u32, 7, 19]);
                let mut it = v.try_iter().unwrapped();
                it.next_back().unwrap()
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("result == 19", "result == 7"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sorted_map_iteration_reads_the_winning_write_for_each_key() {
    let body = r#"
        use soroban_sdk::iter::UnwrappedEnumerable;
        #[contractimpl] impl Test {
            pub fn sorted(e: Env, last: u32) -> (u32, u32, u32, u32)
            reads {} ensures { result == (2u32, 17u32, 9u32, last) } {
                let mut m = Map::from_array(&e, [(9u32, 3u32), (2, 17)]);
                m.set(9, last);
                let mut it = m.try_iter().unwrapped();
                let (k, x) = it.next().unwrap();
                let (l, y) = it.next_back().unwrap();
                (k, x, l, y)
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("9u32, last", "9u32, 3u32"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn retyping_a_raw_vector_is_lazy_and_keeps_the_actual_element_tags() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn inspect(e: Env) -> bool
            reads {} ensures { result } {
                let raw = Vec::from_array(&e, [Val::TRUE.to_val(), Val::from_u32(7).to_val()]);
                let lazy = Vec::<u32>::from_val(&e, &&raw);
                lazy.try_get(0).is_err() && lazy.get_unchecked(1) == 7
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("is_err()", "is_ok()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn a_bad_element_traps_only_on_a_live_infallible_read() {
    let source = r#"#[contractimpl] impl Test {
        pub fn read(e: Env, bad: bool) -> u32
        reads {} traps_if { bad } ensures { result == 11 } {
            let raw = Vec::from_array(&e, [Val::TRUE.to_val()]);
            let v = Vec::<u32>::from_val(&e, &&raw);
            if bad { v.get(0).unwrap_or(11) } else { v.get(1).unwrap_or(11) }
        }
    }"#;
    for bad in [
        "v.get(0).unwrap_or(11)",
        "v.get_unchecked(0)",
        "v.back_unchecked()",
    ] {
        let body = source.replace("v.get(0).unwrap_or(11)", bad);
        model(&body);
        let failure = rejected(&body.replace("traps_if { bad }", "traps_if { !bad }"));
        assert!(failure.contains("traps_if"), "{failure}");
    }
}

#[test]
fn the_val_view_of_typed_values_exposes_words_after_updates() {
    let body = r#"#[contractimpl] impl Test {
        pub fn edited(e: Env, x: u32) -> bool
        reads {} ensures { result } {
            let mut xs = Vec::from_array(&e, [3u32, 8]);
            xs.set(1, x);
            xs.push_front(1);
            xs.insert(1, 2);
            xs.push_back(9);
            let words = Vec::<Val>::from_val(&e, &xs);
            words.get_unchecked(3).shallow_eq(&Val::from_u32(x).to_val()) &&
                words.get_unchecked(1).shallow_eq(&Val::from_u32(2).to_val()) &&
                words.front_unchecked().shallow_eq(&Val::from_u32(1).to_val()) &&
                words.back_unchecked().shallow_eq(&Val::from_u32(9).to_val())
        }
    }"#;
    model(body);
    let failure = rejected(&body.replace("get_unchecked(3)", "get_unchecked(2)"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn lazy_arguments_can_have_bad_vector_or_map_elements() {
    for source in [
        "pub fn test(v: Vec<u32>) -> bool reads {} ensures { result } { v.try_get(0).is_ok() }",
        "pub fn test(m: Map<u32,u32>) -> bool reads {} ensures { result } { m.try_get(1).is_ok() }",
        "pub fn test(m: Map<u32,u32>) -> bool reads {} requires { m.len()>0 } ensures { result } {
            let mut it=m.try_iter(); it.next().unwrap().is_ok()
        }",
    ] {
        let failure = rejected(&format!("#[contractimpl] impl Test {{ {source} }}"));
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn raw_words_keep_immediates_but_a_host_object_may_get_a_new_handle() {
    let body = r#"#[contractimpl] impl Test {
        pub fn read(e: Env, x: Val) -> (bool, bool)
        reads {} ensures { result.0 && (x.is_object() || result.1) } {
            let v = Vec::from_array(&e, [x]);
            let y = v.get_unchecked(0);
            (x.is_object() == y.is_object(), x.shallow_eq(&y))
        }
    }"#;
    model(body);
    let failure = rejected(&body.replace("x.is_object() || ", ""));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn successful_checked_getters_recover_the_payload_and_some_flag() {
    let source = r#"#[contractimpl] impl Test {
        pub fn read(e: Env, n: u32) -> (u32,u32)
        reads {} ensures { result == (n, 11u32) } {
            let v = Vec::from_array(&e, [n]);
            let m = Map::from_array(&e, [(2u32, 11u32)]);
            (v.try_get(0).unwrap().unwrap(), m.try_get(2).unwrap().unwrap())
        }
    }"#;
    model(source);
    let failure = rejected(&source.replace("(n, 11u32)", "(11u32, n)"));
    assert!(failure.contains("ensures"), "{failure}");
    let presence = r#"#[contractimpl] impl Test {
        pub fn read(e: Env) -> bool reads {} ensures { result } {
            let v = Vec::from_array(&e, [0u32]);
            v.try_get(0).unwrap().is_some() && v.try_get(1).unwrap().is_none()
        }
    }"#;
    model(presence);
    let failure = rejected(&presence.replace("is_some()", "is_none()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn fallible_map_items_retain_void_error_and_object_tags_without_copying_handles() {
    let body = r#"
        use soroban_sdk::iter::UnwrappedEnumerable;
        #[contractimpl] impl Test {
            pub fn inspect(e: Env, x: Val) -> (bool, bool)
            reads {} ensures { result.0 } {
                let mut m: Map<u32, Val> = Map::new(&e);
                m.set(1, Val::VOID.to_val());
                m.set(2, Error::from_contract_error(7).to_val());
                m.set(3, x);
                let mut it = m.try_iter().unwrapped();
                let (a, first) = it.next().unwrap();
                let (b, second) = it.next().unwrap();
                let (c, last) = it.next().unwrap();
                (a == 1 && b == 2 && c == 3 && first.is_void()
                    && second.shallow_eq(&Error::from_contract_error(7).to_val())
                    && x.is_object() == last.is_object(), x.shallow_eq(&last))
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("result.0", "result.1"),
        body.replace("second.shallow_eq", "first.shallow_eq"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn lazy_enum_reads_reject_boolean_words_with_the_same_numeric_payload() {
    let body = r#"
        #[contracttype] #[derive(Clone)] #[repr(u32)] pub enum Grade { First = 1 }
        #[contracterror] #[derive(Copy, Clone, Debug)] #[repr(u32)] pub enum Problem { First = 1 }
        #[contractimpl] impl Test {
            pub fn inspect(e: Env) -> bool
            reads {} ensures { result } {
                let raw = Vec::from_array(&e, [Val::TRUE.to_val()]);
                let plain = Vec::<Grade>::from_val(&e, &&raw);
                let errors = Vec::<Problem>::from_val(&e, &&raw);
                plain.try_get(0).is_err() && errors.try_get(0).is_err()
            }
        }"#;
    model(body);
    for name in ["plain", "errors"] {
        let failure = rejected(&body.replace(
            &format!("{name}.try_get(0).is_err()"),
            &format!("{name}.try_get(0).is_ok()"),
        ));
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn a_cloned_bidirectional_cursor_keeps_callback_returns_local_to_each_pull() {
    let body = r#"#[contractimpl] impl Test {
        pub fn ends(e: Env) -> (u32, u32, u32, u32)
        reads {} ensures { result == (21u32, 3u32, 21u32, 3u32) } {
            let items = Vec::from_array(&e, [3u32, 7, 19]);
            let mut it = items.iter().map(|n| {
                let saved = n + 2;
                if n == 19 { return saved; }
                n
            });
            let mut copy = it.clone();
            (it.next_back().unwrap(), copy.next().unwrap(),
                copy.next_back().unwrap(), it.next().unwrap())
        }
    }"#;
    model(body);
    let failure = rejected(&body.replace("21u32, 3u32)", "7u32, 7u32)"));
    assert!(failure.contains("ensures"), "{failure}");
    // The early return scopes the callback. Relocation must still see
    // writes inside that block and refuse to duplicate a mutable borrow.
    let writing = body
        .replace("let mut it =", "let mut calls = 0u32; let mut it =")
        .replace("return saved;", "calls += 1; return saved;");
    let failure = error(&writing);
    assert!(failure.contains("mutates a borrowed capture"), "{failure}");
}

#[test]
fn an_allocated_vector_uses_the_forward_cursor_with_its_own_position() {
    let body = r#"
        extern crate alloc;
        use alloc::vec::Vec as List;
        #[contractimpl] impl Test {
            pub fn first() -> (u32, u32)
            reads {} ensures { result == (9u32, 7u32) } {
                let items = List::from([9u32, 7]);
                let mut it = items.iter().copied();
                (it.next().unwrap(), it.next().unwrap())
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("9u32, 7u32", "9u32, 9u32"));
    assert!(failure.contains("ensures"), "{failure}");
    let failure = error(&body.replace("(it.next()", "let mut copy = it.clone(); (copy.next()"));
    assert!(failure.contains("indexed collection iterator"), "{failure}");
}

#[test]
fn optional_and_unchecked_reads_observe_the_same_word_as_try_get() {
    for (args, condition, body) in [
        (
            "xs:Vec<u32>",
            "!xs.is_empty() && xs.try_get(0).is_ok()",
            "xs.get_unchecked(0)",
        ),
        (
            "xs:Vec<u32>",
            "xs.try_get(0).is_ok()",
            "xs.get(0).unwrap_or(17)",
        ),
        (
            "xs:Vec<u32>",
            "xs.try_first().is_ok()",
            "xs.first().unwrap_or(17)",
        ),
        (
            "xs:Vec<u32>",
            "xs.try_last().is_ok()",
            "xs.last().unwrap_or(17)",
        ),
        (
            "xs:Map<u32,u32>, k:u32",
            "xs.try_get(k).is_ok()",
            "xs.get(k).unwrap_or(17)",
        ),
        (
            "xs:Map<u32,u32>, k:u32",
            "xs.contains_key(k) && xs.try_get(k).is_ok()",
            "xs.get_unchecked(k)",
        ),
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{
            pub fn read({args}) -> u32 requires {{ {condition} }} {{ {body} }}
        }}"
        );
        model(&source);
        let failure = rejected(&source.replace("is_ok()", "is_err()"));
        assert!(
            failure.contains("No successful execution"),
            "{source}: {failure}"
        );
        let mut no_check = source.replace(condition, "true");
        if body.contains("unchecked") {
            no_check = source.replace(condition, condition.split(" && ").next().unwrap());
        }
        let failure = rejected(&no_check);
        assert!(
            failure.contains("checked operation fails under the stated preconditions"),
            "{source}: {failure}"
        );
    }
}

#[test]
fn lazy_reads_stop_at_the_requested_index_and_observe_new_writes() {
    model(
        r#"#[contractimpl] impl Test {
        pub fn head(xs:Vec<u32>) -> u32
            requires { xs.len() == 2 && xs.try_first().is_ok() && xs.try_last().is_err() }
        { xs.get_unchecked(0) }

        pub fn update(xs:Vec<u32>, x:u32) -> u32
            requires { !xs.is_empty() && xs.try_first().is_err() }
            ensures { result == x }
        { let mut ys=xs; ys.set(0,x); ys.first_unchecked() }

        pub fn assign(xs:Map<u32,u32>, k:u32, x:u32) -> u32
            requires { xs.try_get(k).is_err() }
            ensures { result == x }
        { let mut ys=xs; ys.set(k,x); ys.get_unchecked(k) }
    }"#,
    );
}

#[test]
fn positional_iteration_checks_both_coordinates_on_a_live_read() {
    let body = r#"#[contractimpl] impl Test {
        pub fn read(m:Map<u32,u32>) -> u32
            requires { !m.is_empty() }
        { let mut it=m.iter(); let pair=it.next().unwrap(); pair.0 }
    }"#;
    for ret in ["pair.0", "pair.1"] {
        let failure = rejected(&body.replace("pair.0", ret));
        assert!(
            failure.contains("checked operation fails under the stated preconditions"),
            "{failure}"
        );
    }
}

#[test]
fn sdk_collection_words_preserve_rust_presence_until_serialization() {
    let body = r#"
        #[contracttype] pub struct Marker(pub Option<Val>);
        #[contractimpl] impl Test {
            pub fn observe(e: Env, raw: Val) -> (bool, bool, bool, bool, bool)
                reads {}
                ensures { result.0 }
                ensures { result.1 == raw.is_void() && result.2 == raw.is_void() }
                ensures { result.3 == raw.is_void() && result.4 == raw.is_void() }
            {
                let item: Option<Val> = Some(raw);
                let tuple = (item,);
                let mut values = vec![&e, item];
                let mut entries = map![&e, (1u32, item)];
                let mut pairs = vec![&e, tuple];
                let records = vec![&e, Marker(item)];
                values.push_back(item);
                entries.set(2, item);
                pairs.set(0, tuple);
                let pair: (Option<Val>,) = pairs.get_unchecked(0);
                (
                    item.is_some(),
                    values.last_unchecked().is_none(),
                    entries.get_unchecked(2).is_none(),
                    pair.0.is_none(),
                    records.get_unchecked(0).0.is_none(),
                )
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("item.is_some()", "item.is_none()"),
        body.replace("pair.0.is_none()", "tuple.0.is_none()"),
        body.replace("result.4 == raw.is_void()", "result.4 != raw.is_void()"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_collection_words_use_the_same_conversion_for_fixed_arrays_and_extend() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn collect(e: Env, raw: Val) -> (u32, u32, u32, bool, bool)
                reads {}
                ensures { result == (2u32, 1u32, 1u32, raw.is_void(), true) }
            {
                let inputs = [Some(raw)];
                let present = inputs[0].is_some();
                let mut values = Vec::from_array(&e, inputs);
                values.extend_from_array(inputs);
                let copied = Vec::from_iter(&e, inputs);
                let typed: Vec<Option<Val>> = Vec::from_iter(&e, inputs);
                let rows = [(7u32, Some(raw))];
                let entries = Map::from_array(&e, rows);
                (values.len(), copied.len(), typed.len(), entries.get_unchecked(7).is_none(), present)
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("2u32, 1u32", "1u32, 1u32"),
        body.replace("inputs[0].is_some()", "inputs[0].is_none()"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_collection_words_snapshot_each_key_before_evaluating_its_value() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn run(e: Env) -> (u32, u32, u32)
                reads {}
                ensures { result == (3u32, 17u32, 21u32) }
            {
                let mut key = 1u32;
                let m = map![&e,
                    (key, { key += 1; 17u32 }),
                    (key, { key += 1; 21u32 })
                ];
                (key, m.get_unchecked(1), m.get_unchecked(2))
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("17u32, 21u32", "21u32, 17u32"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sdk_collection_words_do_not_authorize_opaque_errors_or_tuple_retyping() {
    for expression in [
        "vec![&e, v.try_first()].to_vals().to_val()",
        "map![&e, (1u32, v.try_first())].values().to_vals().to_val()",
        "vec![&e, (Some(raw), v.try_first())].to_vals().to_val()",
        "{ let a = [(Some(raw), v.try_first())]; Vec::from_array(&e, a).to_val() }",
        "{ let a = [v.try_first()]; raw }",
    ] {
        let err = error(&format!(
            "#[contractimpl] impl Test {{ pub fn leak(e: Env, raw: Val, v: Vec<u32>) -> Val {{ {expression} }} }}"
        ));
        assert!(err.contains("local SDK result"), "{err}");
    }
    let err = error(
        r#"
        #[contractimpl] impl Test {
            pub fn wrong(e: Env, raw: Val) -> Val {
                let row = (Some(raw), 1u32);
                let v: Vec<(Option<Val>, bool)> = vec![&e, row];
                v.to_val()
            }
        }"#,
    );
    assert!(err.contains("expected") && err.contains("Bool"), "{err}");
}

#[test]
fn sdk_collection_words_preserve_explicit_extend_owner_and_element() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn extend(e: Env, raw: Val) -> (bool, bool)
                reads {}
                ensures { result.0 == raw.is_void() && result.1 == raw.is_void() }
            {
                let inputs = [Some(raw)];
                let mut dst = Vec::<Option<Val>>::new(&e);
                <Vec<Option<Val>> as Extend<Option<Val>>>::extend(&mut dst, inputs);
                Extend::<Option<Val>>::extend(&mut dst, inputs.iter().copied());
                (dst.get_unchecked(0).is_none(), dst.get_unchecked(1).is_none())
            }
        }"#;
    model(body);
    let bad = rejected(&body.replace("result.0 ==", "result.0 !="));
    assert!(bad.contains("ensures"), "{bad}");
    for mismatched in [
        body.replace("as Extend<Option<Val>>", "as Extend<Option<u32>>"),
        body.replace("<Vec<Option<Val>> as", "<Vec<Option<u32>> as"),
    ] {
        let failure = error(&mismatched);
        assert!(failure.contains("extend type does not match"), "{failure}");
    }
}

#[test]
fn sdk_collection_words_run_each_mapper_once_before_serializing_its_item() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn collect(e: Env, raw: Val) -> (u32, u32, bool, bool)
                reads {}
                ensures { result == (123u32, 3u32, raw.is_void(), true) }
            {
                let mut trace = 0u32;
                let mut values = Vec::from_iter(&e, [1u32, 2].into_iter().map(|n| {
                    trace = 10u32 * trace + n;
                    Some(raw)
                }));
                values.extend([3u32].into_iter().map(|n| {
                    trace = 10u32 * trace + n;
                    Some(Val::from_void().to_val())
                }));
                (
                    trace,
                    values.len(),
                    values.get_unchecked(0).is_none(),
                    values.get_unchecked(2).is_none(),
                )
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("123u32", "213u32"),
        body.replace("Some(Val::from_void().to_val())", "Some(raw)"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let invalid = error(
        r#"#[contractimpl] impl Test {
            pub fn leak(e: Env, values: Vec<u32>) -> Val {
                let items = Vec::from_iter(&e, [0u32].into_iter().map(|i| values.try_get(i)));
                items.to_vals().to_val()
            }
        }"#,
    );
    assert!(invalid.contains("local SDK result"), "{invalid}");
}

#[test]
fn sdk_collection_words_keep_present_void_in_annotated_arrays_and_borrowed_slices() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn inspect(e: Env, raw: Val) -> (bool, bool, bool, bool)
                reads {}
                ensures { result == (true, true, true, raw.is_void()) }
            {
                let a: [Option<Val>; 1] = [Some(raw)];
                let repeated: [Option<Val>; 1] = [Some(raw); 1];
                let view: &[Option<Val>] = &a;
                let through_view = view[0].is_some();
                let stored = Vec::from_array(&e, a);
                (
                    a[0].is_some(),
                    repeated[0].is_some(),
                    through_view,
                    stored.get_unchecked(0).is_none(),
                )
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("view[0].is_some()", "view[0].is_none()"),
        body.replace("raw.is_void()", "false"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let bad = error(&body.replace("view: &[Option<Val>]", "view: &[Option<u32>]"));
    assert!(bad.contains("slice element type"), "{bad}");
}

#[test]
fn sdk_collection_words_annotated_array_map_converts_only_at_the_sdk_boundary() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn map_item(e: Env, raw: Val) -> (u32, bool, bool)
                reads {}
                ensures { result == (2u32, true, raw.is_void()) }
            {
                let mut calls = 0u32;
                let marks: [Option<Val>; 1] = [raw].map(|v| {
                    calls += 1;
                    Some(v)
                });
                let flags = marks.map(|v| { calls += 1; v.is_some() });
                let encoded = Vec::from_array(&e, marks);
                (calls, flags[0], encoded.get_unchecked(0).is_none())
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("true, raw.is_void()", "!raw.is_void(), raw.is_void()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sdk_collection_words_pass_fixed_arrays_to_private_helpers_without_serialization() {
    // No user record declarations are needed to preserve a private tag.
    let body = r#"
        fn forward(a: [Option<Val>; 1]) -> [Option<Val>; 1] { a }
        fn observe(a: &[Option<Val>; 1]) -> bool { a[0].is_some() }
        #[contractimpl] impl Test {
            pub fn inspect(e: Env, raw: Val) -> (bool, bool)
                reads {}
                ensures { result == (true, raw.is_void()) }
            {
                let inputs = [Some(raw)];
                let forwarded = forward(inputs);
                let present = observe(&forwarded);
                let encoded = Vec::from_array(&e, forwarded);
                (present, encoded.get_unchecked(0).is_none())
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("a[0].is_some()", "a[0].is_none()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sparse_collection_items_serialize_before_the_outer_option_or_result_is_read() {
    let body = r#"#[contractimpl] impl Test {
        pub fn words(e: Env, raw: Val) -> (bool, bool, bool, bool)
            reads {}
            ensures { result.0 == raw.is_void() }
            ensures { result.1 == raw.is_void() }
            ensures { raw.is_object() || result.2 }
            ensures { raw.is_object() || result.3 }
        {
            let a: Vec<Option<Result<Val, Error>>> = vec![&e, Some(Ok(raw))];
            let b: Vec<Result<Option<Val>, Error>> = vec![&e, Ok(Some(raw))];
            let x = a.to_vals().get_unchecked(0);
            let y = b.to_vals().get_unchecked(0);
            (x.is_void(), y.is_void(), x.shallow_eq(&raw), y.shallow_eq(&raw))
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("result.0 ==", "result.0 !="),
        body.replace("Ok(Some(raw))", "Ok(None)"),
        body.replace("raw.is_object() || result.2", "result.2"),
        body.replace("raw.is_object() || result.3", "result.3"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sparse_collection_items_cover_inferred_storage_and_callback_evaluation() {
    let body = r#"
        type Reply = Result<Option<Val>, Error>;
        type Entry = Option<Result<Val, Error>>;
        #[contractimpl] impl Test {
            pub fn collect(e: Env, raw: Val) -> (u32, u32, bool, bool)
                reads {}
                ensures { result.0 == 12u32 }
                ensures { result.1 == 3u32 }
                ensures { result.2 == raw.is_void() }
                ensures { result.3 }
            {
                let item: Reply = Ok(Some(raw));
                let inputs = [item];
                let mut values = Vec::from_array(&e, inputs);
                let mut trace = 0u32;
                let entries = Vec::from_iter(&e, [1u32, 2].into_iter().map(|n| {
                    trace = trace * 10 + n;
                    let entry: Entry = Some(Ok(raw));
                    entry
                }));
                values.push_front(item);
                values.set(0, Ok(None));
                values.insert(1, item);
                (
                    trace,
                    values.len(),
                    entries.to_vals().get_unchecked(0).is_void(),
                    values.to_vals().get_unchecked(0).is_void(),
                )
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("Some(Ok(raw))", "None"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sparse_collection_items_preserve_a_key_before_the_value_argument_changes_it() {
    let body = r#"
        type Entry = Option<Result<Val, Error>>;
        #[contractimpl] impl Test {
            pub fn edit(e: Env, raw: Val) -> (u32, bool, bool, bool)
                reads {}
                ensures { result.0 == 1u32 }
                ensures { result.1 }
                ensures { result.2 }
                ensures { result.3 }
            {
                let mut key: Entry = Some(Ok(raw));
                let mut m = Map::<Entry, u32>::new(&e);
                m.set(key, { key = None; 7u32 });
                let size = m.len();
                let had = m.contains_key(Some(Ok(raw)));
                let valid = m.try_get(Some(Ok(raw))).unwrap() == Some(7);
                let gone = m.remove(Some(Ok(raw))).is_some();
                (size, had, valid, gone && key.is_none())
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("== Some(7)", "== Some(8)"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sparse_collection_items_keep_error_and_payload_types_exact() {
    for body in [
        "let item: Option<Result<Val, Error>> = Some(Ok(raw)); let v: Vec<Result<Option<Val>, Error>> = vec![&e, item];",
        "let item: Result<Option<Val>, Error> = Ok(Some(raw)); let v: Vec<Option<Result<Val, Error>>> = vec![&e, item];",
        "let item: Option<Result<Val, Error>> = Some(Ok(raw)); let mut v = vec![&e, item]; let bad: Option<Result<u32, Error>> = Some(Ok(1)); v.push_back(bad);",
        "let item: Result<Option<Val>, Error> = Ok(Some(raw)); let mut m = Map::<u32, Option<Result<Val, Error>>>::new(&e); m.set(1, item);",
    ] {
        let source = format!(
            "#[contractimpl] impl Test {{ pub fn bad(e: Env, raw: Val) {{ {body} }} }}"
        );
        let failure = error(&source);
        assert!(failure.contains("expected"), "{failure}");
    }
    let failure = error(
        r#"
        #[contractimpl] impl Test {
            pub fn bad(e: Env, v: Vec<u32>) -> Val {
                let unknown = Some(v.try_get_unchecked(0));
                let values = vec![&e, unknown];
                values.to_vals().to_val()
            }
        }"#,
    );
    assert!(failure.contains("local SDK result"), "{failure}");
}

#[test]
fn sparse_collection_items_to_vals_preserves_lazy_elements_and_winning_updates() {
    let source = r#"#[contractimpl] impl Test {
        pub fn inspect(e: Env, n: u32) -> (bool, bool, bool)
            reads {}
            ensures { result == (true, true, true) }
        {
            let raw = Vec::from_array(&e, [Val::TRUE.to_val(), Val::from_u32(0).to_val()]);
            let mut typed = Vec::<u32>::from_val(&e, &&raw);
            typed.set(1, n);
            let words = typed.to_vals();
            (
                typed.try_get(0).is_err(),
                words.get_unchecked(0).shallow_eq(&Val::TRUE.to_val()),
                words.get_unchecked(1).shallow_eq(&Val::from_u32(n).to_val()),
            )
        }
    }"#;
    model(source);
    for wrong in [
        source.replace("is_err()", "is_ok()"),
        source.replace(
            "shallow_eq(&Val::TRUE.to_val())",
            "shallow_eq(&Val::from_u32(1).to_val())",
        ),
        source.replace("typed.set(1, n);", ""),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let lazy_input = r#"#[contractimpl] impl Test {
        pub fn inspect(v: Vec<u32>) -> bool
            reads {}
            requires { v.len() > 0 }
            ensures { result }
        {
            let words = v.to_vals();
            v.try_get(0).is_ok() && !words.get_unchecked(0).is_void()
        }
    }"#;
    let failure = rejected(lazy_input);
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sparse_collection_items_read_only_the_last_write_to_the_same_computed_key() {
    let body = r#"
        type Entry = Option<Result<Val, Error>>;
        #[contractimpl] impl Test {
            pub fn edit(e: Env, raw: Val, clear: bool) -> (bool, bool, u32)
                reads {}
                ensures { result == (true, true, 1u32) }
            {
                let key: Entry = if clear { None } else { Some(Ok(raw)) };
                let mut scores = Map::<Entry, u32>::new(&e);
                scores.set(key, 3);
                let first = scores.try_get(key).unwrap();
                scores.set(key, 7);
                let last = scores.try_get(key).unwrap();
                (first == Some(3), last == Some(7), scores.len())
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("first == Some(3)", "first == Some(7)"),
        body.replace("last == Some(7)", "last == Some(3)"),
        body.replace("scores.set(key, 7)", "scores.set(None, 7)"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sparse_collection_items_pass_private_values_without_seeing_wire_sentinels() {
    let body = r#"
        type Entry = Option<Result<Val, Error>>;
        type Reply = Result<Option<Val>, Error>;
        fn relay(x: Entry) -> Entry { x }
        fn deliver(x: &Reply) -> Reply { *x }
        #[contractimpl] impl Test {
            pub fn transit(e: Env, raw: Val) -> (bool, bool, bool, bool)
                reads {}
                ensures { result.0 && result.1 }
                ensures { result.2 == raw.is_void() }
                ensures { result.3 == raw.is_void() }
            {
                let entry: Entry = Some(Ok(raw));
                let reply: Reply = Ok(Some(raw));
                let first = relay(entry);
                let last = deliver(&reply);
                let xs = vec![&e, first];
                let ys = vec![&e, last];
                (
                    first.unwrap().is_ok(),
                    last.unwrap().is_some(),
                    xs.to_vals().get_unchecked(0).is_void(),
                    ys.to_vals().get_unchecked(0).is_void(),
                )
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("first.unwrap().is_ok()", "first.unwrap().is_err()"),
        body.replace("last.unwrap().is_some()", "last.unwrap().is_none()"),
        body.replace(
            "fn deliver(x: &Reply) -> Reply { *x }",
            "fn deliver(x: &Reply) -> Reply { Ok(None) }",
        ),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let invalid = error(&body.replace("relay(entry)", "relay(reply)"));
    assert!(invalid.contains("expected"), "{invalid}");
}

#[test]
fn sparse_collection_items_typed_get_distinguishes_hits_from_empty_slots() {
    let body = r#"
        type Entry = Option<Result<Val, Error>>;
        type Reply = Result<Option<Val>, Error>;
        #[contractimpl] impl Test {
            pub fn read(e: Env, raw: Val) -> (bool, bool, bool, bool)
                reads {}
                ensures { result == (true, true, true, true) }
            {
                let items: Vec<Entry> = vec![&e, Some(Ok(raw))];
                let entries: Map<u32, Reply> = map![&e, (1, Ok(Some(raw)))];
                let a: Option<Entry> = items.get(0);
                let b: Option<Entry> = items.get(1);
                let c: Option<Reply> = entries.get(1);
                let d: Option<Reply> = entries.get(2);
                (a.is_some(), b.is_none(), c.is_some(), d.is_none())
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("items.get(0)", "items.get(1)"),
        body.replace("entries.get(2)", "entries.get(1)"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let invalid = error(&body.replace("a: Option<Entry>", "a: Option<Reply>"));
    assert!(invalid.contains("expected"), "{invalid}");
}

#[test]
fn sparse_collection_items_export_only_the_completed_nested_value() {
    for (ty, value, missing, none) in [
        (
            "Option<Result<Val, Rejected>>",
            "Some(Ok(raw))",
            "None",
            "result.is_none()",
        ),
        (
            "Result<Option<Val>, Rejected>",
            "Ok(Some(raw))",
            "Ok(None)",
            "result.unwrap().is_none()",
        ),
    ] {
        let body = format!(
            r#"
            #[contracterror] #[derive(Clone, Copy, Debug)] #[repr(u32)]
            pub enum Rejected {{ Denied = 7 }}
            #[contractimpl] impl Test {{
                pub fn submit(raw: Val, early: bool) -> {ty}
                    reads {{}}
                    traps_if {{ raw.get_payload() % 256u64 == 3u64 }}
                    ensures {{ {none} == raw.is_void() }}
                {{
                    let item: {ty} = {value};
                    if early {{ return item; }}
                    item
                }}
            }}"#
        );
        model(&body);
        let wrong = rejected(&body.replace("3u64", "4u64"));
        assert!(wrong.contains("traps_if"), "{wrong}");
        let wrong = rejected(&body.replace("== raw.is_void()", "!= raw.is_void()"));
        assert!(wrong.contains("ensures"), "{wrong}");
        let wrong = rejected(&body.replace("return item;", &format!("return {missing};")));
        assert!(
            wrong.contains("traps_if") || wrong.contains("ensures"),
            "{wrong}"
        );
    }
}

#[test]
fn sparse_collection_items_export_residuals_and_reject_swapped_carriers() {
    let body = r#"#[contractimpl] impl Test {
        pub fn emit(n: u32, fail: bool) -> Result<Option<Val>, Error>
            reads {}
            traps_if { fail }
            ensures { result.unwrap().is_some() }
        {
            let gate: Result<u32, Error> = if fail { Err(Error::from_contract_error(7)) } else { Ok(n) };
            let x = gate?;
            Ok(Some(Val::from_u32(x).to_val()))
        }
    }"#;
    model(body);
    let wrong = rejected(&body.replace("traps_if { fail }", "traps_if { !fail }"));
    assert!(wrong.contains("traps_if"), "{wrong}");
    let invalid = error(&body.replace(
        "Ok(Some(Val::from_u32(x).to_val()))",
        "{ let entry: Option<Result<Val, Error>> = Some(Ok(Val::from_u32(x).to_val())); entry }",
    ));
    assert!(invalid.contains("expected"), "{invalid}");
}

#[test]
fn sparse_direct_calls_keep_caller_effect_order_and_export_rules() {
    let source = r#"
        #[contractimpl] impl Test {
            pub fn write(e: Env, who: Address, early: bool, raw: Val, n: u32)
                -> Option<Result<Val, Error>>
                requires_auth { who }
                modifies { instance[5u32] }
                traps_if { raw.get_payload() % 256u64 == 3u64 }
                ensures { result.is_none() == raw.is_void() }
            {
                who.require_auth();
                e.storage().instance().set(&5u32, &n);
                if early { return Some(Ok(raw)); }
                Some(Ok(raw))
            }

            pub fn use_write(e: Env, owner: Address, early: bool, raw: Val) -> (bool,u32,u32)
                requires_auth { owner }
                reads { instance[5u32] }
                modifies { instance[5u32] }
                ensures { result == (true, 12u32, 12u32) }
            {
                let mut trace = 0u32;
                let answer = Self::write(e.clone(),owner,early,
                    {trace = 1; raw}, {trace = trace * 10 + 2; trace});
                let saved: u32 = e.storage().instance().get(&5u32).unwrap();
                (answer.unwrap().is_ok(), saved, trace)
            }
        }
    "#;
    model(source);
    for (bad, label) in [
        (
            source
                .replace(
                    "owner: Address, early:",
                    "owner: Address, other: Address, early:",
                )
                .replace("requires_auth { owner }", "requires_auth { other }"),
            "auth",
        ),
        (
            source.replace("reads { instance[5u32] }", "reads {}"),
            "read",
        ),
        (
            source.replace("modifies { instance[5u32] }", "modifies {}"),
            "modif",
        ),
        (
            source.replace("result.is_none() ==", "result.is_none() !="),
            "ensures",
        ),
        (
            source.replace("trace * 10 + 2", "trace * 10 + 3"),
            "ensures",
        ),
    ] {
        let failure = rejected(&bad);
        assert!(failure.contains(label), "{failure}");
    }
}

#[test]
fn sparse_direct_calls_include_function_items_and_nested_direct_invocation() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn wrapped(raw: Val) -> Option<Val>
                reads {} ensures { result.is_none() == raw.is_void() }
            { Some(raw) }
            pub fn success(raw: Val) -> Result<Val, Error>
                reads {} traps_if { raw.get_payload() % 256u64 == 3u64 }
            { Ok(Self::wrapped(raw).unwrap()) }
            pub fn inspect(first: Option<Val>, last: Result<Val, Error>) -> bool
                reads {} ensures { result == (first.is_some() && last.is_ok()) }
            { first.is_some() && last.is_ok() }
            pub fn run(raw: Val) -> bool
                reads {} ensures { result }
            {
                let a = [raw].map(Self::wrapped);
                let b = Self::success(raw);
                Self::inspect(a[0], b) && Test::wrapped(raw).is_some()
            }
        }
    "#;
    model(body);
    let failure = rejected(&body.replace(
        "Test::wrapped(raw).is_some()",
        "Test::wrapped(raw).is_none()",
    ));
    assert!(failure.contains("ensures"), "{failure}");
    let names = error(&body.replace("Test::wrapped(raw)", "__rattle_monoDirect0(raw)"));
    assert!(names.contains("original contract method"), "{names}");
    let duplicate = error(&body.replace("fn wrapped(", "fn __rattle_monoDirect0("));
    assert!(duplicate.contains("reserved"), "{duplicate}");
}

#[test]
fn sparse_direct_calls_do_not_hide_recursion_behind_a_wrapper() {
    let src = crate::contract(
        r#"#[contractimpl] impl Test {
        pub fn again(v: Val) -> Option<Val>
            reads {}
        { Self::again(v) }
    }"#,
    );
    let failure = match crate::compile(&src, true) {
        Err(e) => e.to_string(),
        Ok(module) => crate::verify(&module.wasm, &module.checks.unwrap().contracts, None)
            .unwrap_err()
            .to_string(),
    };
    assert!(failure.contains("recursive"), "{failure}");
}

#[test]
fn sparse_direct_calls_accept_a_checked_wire_item_in_a_function_callback() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn seen(item: Option<Val>) -> bool
                reads {} ensures { result == item.is_some() }
            { item.is_some() }
            pub fn run(e: Env, raw: Val) -> (bool, bool, bool)
                reads {} ensures { result == (!raw.is_void(), false, true) }
            {
                let row: Vec<Option<Val>> = vec![&e, Some(raw)];
                let hit = row.get(0).is_some_and(Self::seen);
                let miss = row.get(1).is_some_and(Self::seen);
                let local = [Some(raw)].map(Self::seen);
                (hit, miss, local[0])
            }
        }
    "#;
    model(body);
    for bad in [
        body.replace("!raw.is_void()", "raw.is_void()"),
        body.replace("row.get(1)", "row.get(0)"),
        body.replace("local[0]", "hit"),
    ] {
        let failure = rejected(&bad);
        assert!(failure.contains("ensures"), "{failure}");
    }
    let bad = error(&body.replace("item: Option<Val>", "item: Option<u32>"));
    assert!(bad.contains("expected"), "{bad}");
}

#[test]
fn sdk_byte_arrays_stay_rust_elements_in_a_vector() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn probe(e:Env)->(bool,bool,bool)
                reads {} ensures { result.0 && result.1 && result.2 } {
                let values = [[1u8,2,3,4], [8u8;4]];
                let mut items = Vec::<[u8;4]>::from_array(&e, values);
                items.push_back([9u8;4]);
                let present=items.get(2);
                let lost=items.get(3);
                (present.is_some(),lost.is_none(),items.len()==3)
            }
        }"#;
    model(body);
    for other in [
        body.replace("get(2)", "get(3)"),
        body.replace("get(3)", "get(1)"),
    ] {
        let failure = rejected(&other);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn nested_byte_collections_preserve_each_page_and_its_membership() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn probe(e: Env, key: u32) -> (u32, bool)
                reads {} ensures { result.0 == 2 && result.1 == (key == 7) } {
                let mut row = Vec::<[u8; 4]>::from_array(&e, [[1u8; 4]]);
                row.push_back([2u8; 4]);
                let mut pages = Map::<u32, Vec<[u8; 4]>>::new(&e);
                pages.set(7, row);
                let mut history = Vec::<Map<u32, Vec<[u8; 4]>>>::new(&e);
                history.push_back(pages);
                let saved = history.get_unchecked(0);
                (saved.get_unchecked(7).len(), saved.contains_key(key))
            }
            pub fn keys(e: Env) -> u32
                reads {} ensures { result == 1 } {
                let mut row = Map::<[u8; 4], Option<[u8; 4]>>::new(&e);
                row.set([9u8; 4], None);
                let mut rows = Vec::<Map<[u8; 4], Option<[u8; 4]>>>::new(&e);
                rows.push_back(row);
                rows.get_unchecked(0).len()
            }
        }"#;
    model(body);
    for changed in [
        body.replace("row.push_back([2u8; 4]);", ""),
        body.replace("saved.contains_key(key)", "saved.contains_key(7)"),
        body.replace("row.set([9u8; 4], None);", ""),
    ] {
        let failure = rejected(&changed);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_fixed_words_in_sparse_collections_keep_outer_presence() {
    let source = r#"
        type Word = [u8; 4];
        #[contractimpl] impl Test {
            pub fn probe(e: Env, key: u32) -> (bool, bool, bool)
                reads {}
                ensures { result.0 && result.1 && result.2 == (key == 5) }
            {
                let mut left = Vec::<Option<Result<Word, Error>>>::new(&e);
                left.push_back(None);
                let mut right = Map::<u32, Result<Option<Word>, Error>>::new(&e);
                right.set(2, Ok(None));
                let mut pages = Map::<u32, Option<Vec<Word>>>::new(&e);
                pages.set(5, Some(Vec::<Word>::new(&e)));
                (left.get(0).is_some(), right.get(2).is_some(), pages.contains_key(key))
            }
        }"#;
    model(source);
    for changed in [
        source.replace("left.get(0)", "left.get(1)"),
        source.replace("right.get(2)", "right.get(3)"),
        source.replace("pages.set(5", "pages.set(6"),
    ] {
        let why = rejected(&changed);
        assert!(why.contains("ensures"), "{why}");
    }
}

#[test]
fn sdk_sparse_byte_members_keep_element_and_error_constraints() {
    for body in [
        "let _ = Vec::<Option<(u32,[u16;4])>>::new(&e);",
        "let _ = Vec::<Option<Result<[u32;4],Error>>>::new(&e);",
        "let _ = Map::<u32,Result<Option<[i8;4]>,Error>>::new(&e);",
        "let _ = Map::<u32,Option<Vec<[u16;4]>>>::new(&e);",
        "let _ = Vec::<Result<Option<[u8;4]>,[u8;4]>>::new(&e);",
        "let _ = Vec::<Result<Option<[u8;4]>,ConversionError>>::new(&e);",
        "let mut v=Vec::<Option<Result<[u8;4],Error>>>::new(&e);v.push_back(Some(Ok([1u8;3])));",
        "let mut m=Map::<u32,Option<Vec<[u8;4]>>>::new(&e);m.set(1,Some(Vec::<[u8;3]>::new(&e)));",
    ] {
        let why = error(&format!(
            "#[contractimpl] impl Test {{ pub fn f(e:Env) {{ {body} }} }}"
        ));
        assert!(
            why.contains("array")
                || why.contains("error")
                || why.contains("expected")
                || why.contains("result")
                || why.contains("Array")
                || why.contains("length"),
            "{body}: {why}"
        );
    }
}

#[test]
fn collection_conversions_keep_array_widths_and_public_specs_distinct() {
    for bad in [
        "pub fn f(e:Env){let xs=Vec::<[u8;4]>::from_array(&e,[[1u8;3]]);}",
        "pub fn f(e:Env){let mut xs=Vec::<[u8;4]>::new(&e);xs.push_back([1u8;3]);}",
        "pub fn f(e:Env){let xs=Vec::<[u32;4]>::new(&e);}",
        "pub fn f(e:Env){let xs=Map::<[u16;4],u32>::new(&e);}",
        "pub fn f(top:Vec<[u8;4]>)->u32{top.len()}",
        "pub fn f(top:Vec<([u8;4],u32)>)->u32{top.len()}",
        "pub fn f(e:Env){let xs=Map::<([u8;4],u32),([u16;3],u32)>::new(&e);}",
        "pub fn f(e:Env){let mut xs=Vec::<([u8;4],u32)>::new(&e);xs.push_back(([1u8;3],0));}",
        "pub fn f(top:Map<u32,Option<[u8;4]>>)->u32{top.len()}",
        "pub fn f(top:Map<u32,Vec<[u8;4]>>)->u32{top.len()}",
        "pub fn f(top:Vec<Vec<[u8;4]>>)->u32{top.len()}",
        "pub fn f(e:Env){let xs=Map::<u32,Vec<[u16;4]>>::new(&e);}",
        "pub fn f(e:Env){let xs=Vec::<Map<[u16;4],[u8;4]>>::new(&e);}",
        "pub fn f(e:Env){let xs=Vec::<Map<[u8;4],[u16;4]>>::new(&e);}",
    ] {
        let message = error(&format!("#[contractimpl] impl Test {{ {bad} }}"));
        assert!(
            message.contains("Array") || message.contains("array") || message.contains("length"),
            "{message}"
        );
    }
}

#[test]
fn a_rust_buffer_is_not_an_sdk_array_even_if_its_items_are_serializable() {
    for value in ["n", "Some(raw)"] {
        let bad = error(&format!(
            r#"use alloc::vec::Vec as Buffer;
              #[contractimpl] impl Test {{
                  pub fn prefix(e:Env,n:u32,raw:Val)->u32 {{
                      let input=Buffer::from([{value}]);
                      Vec::from_array(&e,input).len()
                  }}
              }}"#
        ));
        assert!(bad.contains("fixed array or borrowed slice"), "{bad}");
    }
}

#[test]
fn tuple_arrays_serialize_each_member_before_a_typed_read() {
    let source = r#"
        type Row=([u8;4],(Option<[u8;4]>,u32));
        #[contractimpl] impl Test {
            pub fn arg(e:Env,n:u32)->(bool,bool,u32,u32)
                reads {}
                ensures { result.0 && result.1 && result.2 == 2 && result.3 == n }
            {
                let bytes=n.to_be_bytes();
                let a=(bytes,(Some(bytes),n));
                let mut xs=Vec::<Row>::from_array(&e,[a]);
                xs.push_back((bytes,(None,0)));
                let row=xs.get(0).unwrap();
                (xs.get(0).is_some(),xs.get(2).is_none(),xs.len(),row.1.1)
            }
        }"#;
    model(source);
    for changed in [
        source.replace("get(0).is_some()", "get(2).is_some()"),
        source.replace("get(2)", "get(1)"),
        source.replace("== 2", "== 1"),
        source.replace("result.3 == n", "result.3 != n"),
    ] {
        let msg = rejected(&changed);
        assert!(msg.contains("ensures"), "{msg}");
    }
}

#[test]
fn tuple_width_failures_report_the_first_malformed_member() {
    let source = r#"
        type Row = ([u8;4], (Option<[u8;4]>,u32));
        #[contractimpl] impl Test {
            pub fn decode(e:Env, id:u32) -> u32
                reads {}
                ensures { result == 9 }
            {
                let row=(id.to_be_bytes(),(Some([1u8;2]), 7u32));
                let input=Vec::from_array(&e,[row]);
                let rows = Vec::<Row>::from_val(&e,&input.to_val());
                match rows.try_get(0) {
                    Err(err) => err.get_code(),
                    Ok(_) => 0,
                }
            }
        }"#;
    model(source);
    let other = source
        .replace("id.to_be_bytes()", "id")
        .replace("== 9", "== 8");
    model(&other);
    for wrong in [
        source.replace("== 9", "== 8"),
        other.replace("== 8", "== 9"),
    ] {
        let msg = rejected(&wrong);
        assert!(msg.contains("ensures"), "{msg}");
    }
}

#[test]
fn optional_widths_only_constrain_present_bytes_and_retyped_vectors_stay_lazy() {
    let body = r#"
        type Row = (u32, Option<[u8;4]>);
        #[contractimpl] impl Test {
            pub fn probe(e:Env, id:u32, include:bool) -> bool
                reads {}
                ensures { result == !include }
            {
                let data:Option<[u8;2]>=if include {Some([1u8;2])} else {None};
                let input=Vec::from_array(&e,[(id,data)]);
                let rows=Vec::<Row>::from_val(&e,&input.to_val());
                rows.try_get(0).is_ok()
            }
        }
    "#;
    model(body);
    assert!(rejected(&body.replace("== !include", "== include")).contains("ensures"));
    let short = body
        .replace("(id,data)", "(id,)")
        .replace("ensures { result == !include }", "requires { true }");
    let why = rejected(&short);
    // A known one-word vector can never satisfy the two-word unpack.
    assert!(why.contains("No successful execution"), "{why}");
}

#[test]
fn row_decoding_distinguishes_a_dynamic_byte_width_from_a_wrong_tag() {
    let body = r#"
        type Row = (u32, [u8;4]);
        #[contractimpl] impl Test {
            pub fn probe(e:Env, id:u32, packet:Bytes) -> u32
                reads {}
                ensures { (packet.len() == 4 && result == 0) || (packet.len() != 4 && result == 9) }
            {
                let input=Vec::from_array(&e,[(id,packet)]);
                let rows=Vec::<Row>::from_val(&e,&input.to_val());
                match rows.try_get(0) { Err(err) => err.get_code(), Ok(_) => 0 }
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("== 9", "== 8")).contains("ensures"));
    let fixed = body.replace("packet:Bytes", "packet:BytesN<3>").replace(
        "(packet.len() == 4 && result == 0) || (packet.len() != 4 && result == 9)",
        "result == 9",
    );
    model(&fixed);
    assert!(rejected(&fixed.replace("== 9", "== 0")).contains("ensures"));
}

#[test]
fn row_and_container_probes_keep_opaque_members_and_wrong_outer_tags_distinct() {
    let body = r#"#[contractimpl] impl Test {
        pub fn scalar(e:Env, n:u32) -> bool
            reads {} ensures { result }
        {
            let raw:Val=n.into_val(&e);
            let decoded:Result<Vec<Val>,ConversionError>=raw.try_into_val(&e);
            decoded.is_err()
        }
        pub fn opaque(e:Env, packet:Option<Bytes>) -> bool reads {} {
            let input=Vec::from_array(&e,[(3u32,packet)]);
            let rows=Vec::<(u32,Option<[u8;4]>)>::from_val(&e,&input.to_val());
            rows.try_get(0).is_ok()
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("decoded.is_err()", "decoded.is_ok()")).contains("ensures"));
    for claim in ["result", "!result"] {
        let bad = body.replace(
            "-> bool reads {} {",
            &format!("-> bool reads {{}} ensures {{ {claim} }} {{"),
        );
        assert!(rejected(&bad).contains("ensures"));
    }
}
