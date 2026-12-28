use crate::{error, model, rejected};

#[test]
fn only_contract_methods_export_the_byte_constructor_observations() {
    let source = include_str!("../host/tests/values/wire/storage_order.rs");
    let bytes = crate::compile_unverified(source).unwrap().wasm;
    let sdk = rattle_soroban::inspect_sdk_wasm(&bytes).unwrap();
    let expected = [
        ("octets", 2),
        ("edits", 2),
        ("byte_rows", 1),
        ("construct", 1),
        ("captures", 1),
        ("extension", 1),
        ("bytes", 1),
        ("data", 1),
        ("pages", 2),
        ("vector", 1),
        ("map", 1),
    ];
    for (name, arity) in expected {
        assert_eq!(sdk.functions[name], arity, "{name}");
    }
    assert!(!sdk.functions.contains_key("snapshot"));
    assert_eq!(sdk.functions.len(), expected.len());
    assert_eq!(sdk.specification.len(), expected.len());
}

#[test]
fn sdk_byte_writes_evaluate_masks_and_shifts_before_the_host_conversion() {
    let body = r#"#[contractimpl] impl Test {
        pub fn edit(e:Env)->(u32,u32,u32,u32)
            reads {}
            ensures { result.0 == 254 && result.1 == 3 }
            ensures { result.2 == 1 && result.3 == 166 }
        {
            let mut fixed = BytesN::<2>::from_array(&e,&[128,255]);
            let first = fixed.first().unwrap();
            let last = fixed.last_unchecked();
            let mut b = Bytes::new(&e);
            b.push_back(last << 1);
            let pushed = b.last().unwrap();
            b.insert(0, (first << 2) | 3);
            Bytes::set(&mut b, 1, !(last << 1));
            fixed.set(0, (last << 2) ^ 0x5a);
            (pushed as u32, b.first().unwrap() as u32, b.get(1).unwrap() as u32,
                fixed.get(0).unwrap() as u32)
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("last << 1);", "last << 2);"),
        body.replace("| 3", "| 7"),
        body.replace("!(last << 1)", "last << 1"),
        body.replace("^ 0x5a", "^ 0x5b"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn checked_byte_reads_agree_with_unchecked_reads_only_in_bounds() {
    let body = r#"#[contractimpl] impl Test {
        pub fn same(input:Bytes, index:u32)->bool
            reads {} ensures { result }
        {
            let checked = input.get(index);
            if index < input.len() {
                checked.unwrap() == input.get_unchecked(index)
            } else {
                checked.is_none()
            }
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("== input.get_unchecked", "!= input.get_unchecked"),
        body.replace("checked.is_none()", "checked.is_some()"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn a_contextual_byte_shift_keeps_its_eight_bit_trap_boundary() {
    let body = r#"#[contractimpl] impl Test {
        pub fn shift(e:Env, amount:u32)->u32
            reads {} requires { amount < 8 } traps_if { amount >= 8 }
            ensures { amount != 0 || result == 128 }
            ensures { amount == 0 || result == 0 }
        {
            let mut b = Bytes::from_array(&e, &[128u8]);
            let first = b.iter().next().unwrap();
            b.push_back(first << amount);
            b.last_unchecked() as u32
        }
    }"#;
    model(body);
    let failure = rejected(&body.replace("result == 128", "result == 127"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sdk_bytes_do_not_take_full_width_host_words_as_byte_arguments() {
    for (bad, message) in [
        ("b.push_back(word);", "expected U8"),
        ("b.set(0, 1u32);", "expected U8"),
        ("b.insert(0, 256);", "outside the range of U8"),
        ("fixed.set(0, 1u16);", "expected U8"),
    ] {
        let failure = error(&format!(
            r#"#[contractimpl] impl Test {{
                pub fn edit(input:Bytes, row:BytesN<2>, word:u32) {{
                    let mut b=input;
                    let mut fixed=row;
                    {bad}
                }}
            }}"#
        ));
        assert!(failure.contains(message), "{bad}: {failure}");
    }
}

#[test]
fn shared_helpers_receive_the_live_slice_through_reborrows() {
    let body = r#"
        fn page(e: &Env, words: &[u8]) -> Bytes {
            Bytes::from_slice(e, words)
        }
        fn nested(e: &Env, words: &[u8]) -> Bytes {
            page(e, &*words)
        }
        fn note(count: &mut u32, words: &[u8]) {
            *count += words.len() as u32;
        }
        #[contractimpl] impl Test {
            pub fn read(e: Env,n: u32) -> (Bytes,Bytes,u32)
                reads {} requires { n <= 3 } traps_if { n > 3 }
                ensures { result.0.len() == n && result.1.len() == 2 && result.2 == n + 4 }
                ensures { n == 0 || result.0.get_unchecked(0) == 9 }
                ensures { result.1.get_unchecked(1) == 98 }
            {
                let row = [7u8, 9, 17, 33];
                let view = &row[1..1 + n as usize];
                let mut count = 0u32;
                note(&mut count, view);
                note(&mut count, &row);
                note(&mut count, &[]);
                (nested(&e, view), nested(&e, b"ab"), count)
            }
        }"#;
    model(body);
    for wrong in [
        body.replace("== n + 4", "== n + 3"),
        body.replace("== 9", "== 7"),
        body.replace("== 98", "== 97"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn private_slices_keep_typed_elements_until_sdk_encoding() {
    let source = r#"
        struct Offset(u32);
        impl Offset {
            fn read(&self, words: &[u32]) -> u32 { words[self.0 as usize] }
        }
        fn present(items: &[Option<Val>]) -> bool { items[0].is_some() }
        #[contractimpl] impl Test {
            pub fn inspect(raw:Val)->(u32,u32,bool)
                reads {} ensures { result.0 == 9 && result.1 == 15 && result.2 }
            {
                let values: [Option<Val>;1] = [Some(raw)];
                let first = Offset(0);
                let second = Offset(1);
                (first.read(&[9,3]), second.read(&[15;2]), present(&values))
            }
        }"#;
    model(source);
    for wrong in [
        source.replace("&& result.2", "&& !result.2"),
        source.replace("first.read", "second.read"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn shared_slice_parameters_do_not_retype_objects_or_become_wire_types() {
    for bad in ["row", "&wrong", "&Bytes::new(&e)", "&Vec::<u32>::new(&e)"] {
        let why = error(&format!(
            r#"fn width(page:&[u8])->u32 {{page.len() as u32}}
            #[contractimpl] impl Test {{
                pub fn inspect(e:Env)->u32 {{
                    let row=[1u8]; let wrong=[1u32]; width({bad})
                }}
            }}"#
        ));
        assert!(why.contains("borrowed &[U8]"), "{why}");
    }
    for (decl, reason) in [
        ("fn rewrite(page:&mut [u8]) {}", "shared slice"),
        ("fn rewrite(mut page:&[u8]) { page[0]=1; }", "without mut"),
        ("fn rewrite(page:&[u8])->&[u8] { page }", "unsupported"),
    ] {
        let why = error(&format!(
            "{decl} #[contractimpl] impl Test {{pub fn run() {{}}}}"
        ));
        assert!(why.contains(reason), "{why}");
    }
    let why = error("#[contractimpl] impl Test { pub fn run(page: &[u8]) {} }");
    assert!(why.contains("unsupported"), "{why}");
}

#[test]
fn byte_extensions_copy_the_live_window_and_preserve_the_other_snapshot() {
    let body = r#"#[contractimpl] impl Test {
        pub fn snapshot(e: Env,n: u32) -> (Bytes, Bytes)
            reads {}
            requires { n >= 1 && n <= 4 }
            traps_if { n < 1 || n > 4 }
            ensures { result.0.len() == n - 1 && result.1.len() == n + 2 }
            ensures { result.1.get_unchecked(n - 1) == 97 && result.1.get_unchecked(n) == 98 }
            ensures { result.1.last_unchecked() == 255 }
        {
            let row = [7u8, 9, 17, 33];
            let page = &row[1..n as usize];
            let left = Bytes::from_slice(&e, &row[1..n as usize]);
            let mut right = Bytes::from_slice(&e, page);
            right.extend_from_slice(b"ab");
            right.extend_from_array(&[255]);
            right.extend_from_slice(&[]);
            (left, right)
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("== 97", "== 98"),
        body.replace("== 255", "== 0"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_array_reuse_snapshots_before_any_fallible_push() {
    let body = r#"#[contractimpl] impl Test {
        pub fn reuse(e: Env, n: u32) -> (u32, Vec<u32>, Vec<u32>, Vec<u32>)
            reads {}
            ensures { result.0 == 9 && result.1.len() == 2 && result.2.len() == 2 }
            ensures { result.1.last_unchecked() == n && result.2.first_unchecked() == 7 }
            ensures { result.3.len() == 6 && result.3.get_unchecked(1) == n }
            ensures { result.3.get_unchecked(2) == 0 && result.3.get_unchecked(3) == 9 }
            ensures { result.3.get_unchecked(4) == 7 && result.3.last_unchecked() == n }
        {
            let row = [7u32, n];
            let direct = Vec::from_array(&e, row);
            let copy = Vec::from_slice(&e, &row);
            let mut items = Vec::from_iter(&e, row);
            let mut observed = 0u32;
            items.extend([observed, { observed = 9; observed }]);
            items.extend([n;0]);
            items.extend([]);
            items.extend(row);
            (observed, direct, copy, items)
        }
        pub fn bounded(e: Env, run: bool) -> Vec<u32>
            reads {} requires { !run } traps_if { run }
            ensures { result.len() == 0 }
        {
            let mut values = Vec::<u32>::new(&e);
            if run {
                let batch = [11u32, 22];
                #[bounded(1)]
                values.extend(batch);
            }
            values
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("first_unchecked() == 7", "first_unchecked() == 9"),
        body.replace("get_unchecked(2) == 0", "get_unchecked(2) == 9"),
        body.replace("get_unchecked(4) == 7", "get_unchecked(4) == n"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn slice_extension_evaluates_arguments_before_any_push_and_visits_zero_repeats() {
    let body = r#"#[contractimpl] impl Test {
        pub fn visit(e:Env, n:u32) -> (u32, Vec<u32>)
            reads {}
            ensures { result.0 == 3 && result.1.len() == 8 }
            ensures { result.1.get_unchecked(1) == 1 && result.1.get_unchecked(2) == 2 }
            ensures { result.1.get_unchecked(3) == 3 && result.1.get_unchecked(4) == n }
            ensures { result.1.get_unchecked(6) == 2 && result.1.last_unchecked() == 2 }
        {
            let mut seen = 0u32;
            let mut v = Vec::from_array(&e, [42u32]);
            v.extend_from_slice(&[]);
            v.extend_from_slice(&[{ seen += 1; n }; 0]);
            v.extend_from_slice(&[seen, { seen += 1; seen }, { seen += 1; seen }]);
            let page = [n,9];
            v.extend_from_slice(&page);
            v.extend_from_slice(&[2;2]);
            (seen,v)
        }
    }"#;
    model(body);
    for wrong in [
        body.replace("== 3 && result.1.len()", "== 2 && result.1.len()"),
        body.replace("get_unchecked(1) == 1", "get_unchecked(1) == 3"),
        body.replace("get_unchecked(4) == n", "get_unchecked(4) == 9"),
    ] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn fixed_and_borrowed_slice_extensions_serialize_private_discriminants() {
    let body = r#"#[contractimpl] impl Test {
        pub fn push(e: Env, raw: Val) -> (bool,bool,bool,u32)
            reads {}
            ensures { result.0 && result.1 == raw.is_void() && result.2 == raw.is_void() && result.3 == 2 }
        {
            let mut v = Vec::<Option<Val>>::new(&e);
            let page: [Option<Val>;1] = [Some(raw)];
            v.extend_from_slice(&page);
            let view: &[Option<Val>] = &page[..];
            v.extend_from_slice(view);
            (page[0].is_some(), v.get_unchecked(0).is_none(), v.get_unchecked(1).is_none(), v.len())
        }
    }"#;
    model(body);
    let failure = rejected(&body.replace("result.2 == raw.is_void()", "result.2 != raw.is_void()"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn sdk_extend_accepts_array_range_and_trait_syntax_without_mutating_copies() {
    let body = r#"
        type Ids = Vec<u64>;
        #[contractimpl] impl Test {
            pub fn samples(e: Env, n: u64) -> (Ids, Ids)
                reads { }
                ensures { result.0.len() == 2 && result.1.len() == 8 }
                ensures { result.1.get_unchecked(2) == n && result.1.last_unchecked() == 7 }
            {
                let mut ids = Ids::from_iter(&e, 0..2);
                let before = ids.clone();
                ids.extend([n; 2]);
                let alias = &mut ids;
                Extend::extend(alias, [4]);
                <Vec<u64> as Extend<u64>>::extend(&mut ids, [5]);
                core::iter::Extend::extend(&mut ids, [6]);
                Vec::extend(&mut ids, [7]);
                (before, ids)
            }
        }"#;
    model(body);
    let failure = rejected(&body.replace("result.0.len() == 2", "result.0.len() == 8"));
    assert!(failure.contains("ensures"), "{failure}");
}

#[test]
fn vector_extension_evaluates_an_array_once_including_zero_repeats() {
    model(
        r#"#[contractimpl] impl Test {
            pub fn repeated(e: Env) -> (u32, Vec<u32>) reads { }
                ensures { result.0 == 2 && result.1.len() == 3 }
                ensures { result.1.first_unchecked() == 1 && result.1.last_unchecked() == 1 }
            {
                let mut count = 0u32;
                let mut items = Vec::<u32>::from_iter(&e, [{count += 1; count}; 3]);
                items.extend([{count += 1; count}; 0]);
                items.extend([]);
                (count, items)
            }
            pub fn empty(e: Env) -> Vec<u32> reads { } ensures { result.is_empty() } {
                Vec::<u32>::from_iter(&e, [])
            }
        }"#,
    );
}

#[test]
fn sdk_vectors_accept_consumed_inputs_and_cloned_snapshots() {
    model(
        r#"#[contractimpl] impl Test {
            pub fn copied(e: Env) -> Vec<u32>
                reads { }
                ensures { result.len() == 6 && result.get_unchecked(4) == 3 }
            {
                let keys = [3u32, 5];
                let mut out = Vec::from_iter(&e, keys.iter().copied().rev());
                out.extend(Some(7u32));
                #[bounded(3)]
                out.extend(out.clone());
                out
            }
            pub fn entries(e: Env, page: Vec<u32>) -> Vec<u32>
                reads { }
                requires { page.len() <= 2 && page.try_get(0).is_ok() && page.try_get(1).is_ok() }
                traps_if { page.len() > 2 || page.try_get(0).is_err() || page.try_get(1).is_err() }
                ensures { result.len() == page.len() }
            {
                #[bounded(2)]
                Vec::from_iter(&e, page)
            }
            pub fn numbers(e: Env) -> Vec<u32>
                reads { }
                ensures { result.len() == 5 && result.last_unchecked() == 4 }
            {
                let base = [0u32, 1];
                let mut v = Vec::<u32>::from_iter(&e, base);
                v.extend(2..=4);
                v
            }
        }"#,
    );
}

#[test]
fn extending_takes_an_eager_snapshot_before_reserving_the_receiver() {
    model(
        r#"#[contractimpl] impl Test {
            pub fn positions(e: Env) -> Vec<u32>
                reads { }
                ensures { result.len() == 6 && result.last_unchecked() == 2 }
            {
                let mut v = Vec::<u32>::from_iter(&e, [8, 9]);
                v.extend([v.len()]);
                #[bounded(3)]
                v.extend(0..v.len());
                v
            }
            pub fn signed(e: Env) -> i32 reads { } ensures { result == -1 } {
                let mut v = Vec::from_iter(&e, 1..3);
                v.extend([-1]);
                v.last_unchecked()
            }
            pub fn wide(e: Env, id: u32) -> Vec<u32> reads { }
                ensures { result.len() == 65 && result.last_unchecked() == id }
            {
                let batch = [id; 65];
                Vec::from_iter(&e, batch)
            }
            pub fn guarded(e: Env, append: bool) -> Vec<u32>
                reads { }
                requires { !append }
                traps_if { append }
                ensures { result.is_empty() }
            {
                let mut v = Vec::<u32>::new(&e);
                if append {
                    #[bounded(1)]
                    v.extend([1, 2]);
                }
                v
            }
        }"#,
    );
}

#[test]
fn vector_extensions_preserve_explicit_bounds_and_checked_mapper_arithmetic() {
    let body = r#"#[contractimpl] impl Test {
        pub fn grow(e: Env, n: u32) -> Vec<u32>
            reads { }
            requires { n < 4294967295 }
            traps_if { n == 4294967295 }
            ensures { result.len() == 2 && result.get_unchecked(1) == n + 1 }
        {
            let mut v = Vec::<u32>::new(&e);
            v.extend([0u32, 1].into_iter().map(|offset| n + offset));
            v
        }
        pub fn limited(e: Env, n: u32) -> Vec<u32>
            reads { }
            requires { n <= 3 }
            traps_if { n > 3 }
            ensures { result.len() == n }
        {
            let mut v = Vec::new(&e);
            #[bounded(3)]
            v.extend(0..n);
            v
        }
    }"#;
    model(body);
    let wrong = body.replace("#[bounded(3)]", "#[bounded(2)]");
    let failure = rejected(&wrong);
    assert!(
        failure.contains("preconditions") && failure.contains("trap"),
        "{failure}"
    );
}

#[test]
fn sdk_map_alias_keeps_its_array_constructor_and_cannot_use_vector_from_iter() {
    let body = r#"type Index = Map<u32, u32>;
        #[contractimpl] impl Test {
            pub fn index(e: Env) -> Index reads { } ensures { result.get(3) == Some(4) } {
                Index::from_array(&e, [(3u32, 4u32)])
            }
        }"#;
    model(body);
    let err = error(&body.replace("Index::from_array", "Index::from_iter"));
    assert!(err.contains("unknown function Index::from_iter"), "{err}");
}

#[test]
fn sdk_vec_does_not_consume_array_references_or_mismatched_elements() {
    for (stmt, reason) in [
        ("v.extend([1u32,2].iter());", "owned iterator items"),
        ("v.extend(1u64..3u64);", "expected U32"),
        (
            "v.extend([1u64].into_iter());",
            "iterator item type mismatch",
        ),
        ("v.extend(&v);", "borrowed"),
        ("v.extend([{ v.push_back(5); 4 }]);", "cannot overwrite"),
        ("v.extend(0..{v.push_back(5); 3});", "cannot overwrite"),
        ("v.extend();", "expects 1"),
        (
            "let mut a = [0u32]; v.extend(a.iter_mut());",
            "owned iterator items",
        ),
        ("let a = [1u32]; v.extend(&a);", "owned iterator items"),
        ("let _t = Vec::from_iter(&e, [1u8; 2]);", "8- and 16-bit"),
        ("let _t = Vec::from_iter(&e, [1u8]);", "8- and 16-bit"),
        ("let _t = Vec::from_iter(&e, 12u32);", "iteration requires"),
        ("let _t = Vec::<u32>::from_iter(&false, [0u32]);", "Env"),
        ("let _t = Vec::from_iter(&e);", "expects 2"),
        ("Extend::extend(v, [1u32]);", "mutable reference"),
        ("Extend::extend(&v, [1u32]);", "mutable reference"),
        ("Extend::<u64>::extend(&mut v, [1u32]);", "does not match"),
        (
            "Extend::<u32,u32>::extend(&mut v, [1u32]);",
            "takes one item",
        ),
        (
            "<Vec<u64> as Extend<u32>>::extend(&mut v,[1u32]);",
            "does not match",
        ),
        ("Vec::<u64>::extend(&mut v,[1u32]);", "does not match"),
        ("Extend::extend(&mut n, [1u32]);", "unknown function"),
        (
            "Ids::from_iter(&e, [1u32]);",
            "expected an SDK collection type",
        ),
        ("Unknown::from_iter(&e, [1u32]);", "unknown function"),
        (
            "(if true { Vec::from_iter } else { Ids::from_iter })(&e, [1u32]);",
            "expected a name",
        ),
        (
            "<Vec<u32> as Other>::extend(&mut v, [1u32]);",
            "expected a name",
        ),
        ("something::Unknown::extend(&mut v, [1u32]);", "unknown"),
    ] {
        let failure = error(&format!(
            "type Ids = u32; #[contractimpl] impl Test {{ pub fn grow(e: Env) {{ let mut v = Vec::<u32>::new(&e); let mut n = 0u32; {stmt} }} }}"
        ));
        assert!(failure.contains(reason), "{stmt} rejected with {failure}");
    }
}

#[test]
fn sdk_slice_calls_borrow_alloc_vectors_once_and_keep_the_original_words() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn sample(e:Env,n:u32)->(Vec<u32>,u32)
                reads {}
                ensures { result.0.len()==5 && result.1==12 }
                ensures { result.0.get_unchecked(0)==n && result.0.get_unchecked(4)==9 }
            {
                let mut visits=0u32;
                let mut items=Vec::<u32>::from_slice(&e,&{
                    visits+=1;
                    alloc::vec::Vec::from([n])
                });
                let mut data=alloc::vec::Vec::from([2u32,3]);
                items.extend_from_slice(&mut data);
                items.extend_from_slice(&{
                    visits=visits*10+2;
                    alloc::vec::Vec::from([8u32,9])
                });
                (items,visits)
            }
        }"#;
    model(body);
    for wrong in [body.replace("==12", "==21"), body.replace("==9", "==8")] {
        let failure = rejected(&wrong);
        assert!(failure.contains("ensures"), "{failure}");
    }
}

#[test]
fn sdk_alloc_slice_coercion_requires_a_borrow_and_matching_elements() {
    for (stmt, reason) in [
        ("let _ = Vec::from_slice(&e,data);", "borrowed slice"),
        ("v.extend_from_slice(data);", "borrowed slice"),
        ("let _ = Vec::from_array(&e,&data);", "borrowed slice"),
        ("v.extend_from_array(&data);", "borrowed slice"),
        ("let _ = Vec::<i32>::from_slice(&e,&data);", "expected Vec"),
        ("v.extend_from_slice(&wrong);", "expected Vec"),
        ("v.extend_from_slice(&v);", "fixed array"),
        (
            "v.extend_from_slice(&[{v.push_back(7); 1u32}]);",
            "cannot overwrite",
        ),
        ("let _ = Vec::from_slice(&e,&v);", "fixed array"),
        (
            "let _ = Vec::from_slice(&e,&alloc::vec::Vec::from([1u8]));",
            "8- and 16-bit",
        ),
    ] {
        let failure = error(&format!(
            r#"#[contractimpl] impl Test {{
            pub fn run(e:Env) {{
                let data=alloc::vec::Vec::from([7u32]);
                let wrong=alloc::vec::Vec::from([7i32]);
                let mut v=Vec::<u32>::new(&e);
                {stmt}
            }}
        }}"#
        ));
        assert!(failure.contains(reason), "{stmt}: {failure}");
    }
}
