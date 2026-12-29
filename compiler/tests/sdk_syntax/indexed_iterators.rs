use crate::{error, model, rejected};

#[test]
fn checked_iterator_fold_uses_the_decoded_item_domain() {
    let source = r#"use soroban_sdk::iter::UnwrappedEnumerable;
    #[contractimpl] impl Test {
        pub fn prefix(xs: Vec<u32>) -> u64
            reads {} ensures { result <= 8589934590u64 }
        {
            UnwrappedEnumerable::unwrapped(xs.into_try_iter())
                .take(2)
                .fold(0u64, |sum, n| sum + u64::from(n))
        }
    }"#;
    model(source);
    for false_claim in [
        source.replace("8589934590", "8589934589"),
        source.replace("take(2)", "take(3)"),
    ] {
        assert!(rejected(&false_claim).contains("ensures"));
    }
}

#[test]
fn checked_signed_items_keep_both_extremes_after_widening() {
    let source = r#"use soroban_sdk::iter::UnwrappedEnumerable;
    #[contractimpl] impl Test {
        pub fn add(xs: Vec<i32>) -> i64
            reads {}
            ensures { result >= -4294967296i64 && result <= 4294967294i64 }
        {
            xs.try_iter().unwrapped().take(2)
                .fold(0i64, |sum, n| sum + i64::from(n))
        }
    }"#;
    model(source);
    for false_claim in [
        source.replace("4294967296", "4294967295"),
        source.replace("4294967294", "4294967293"),
    ] {
        assert!(rejected(&false_claim).contains("ensures"));
    }
}

#[test]
fn checked_bool_words_agree_with_direct_decode_only_on_success() {
    let source = r#"#[contractimpl] impl Test {
        pub fn check(e: Env, word: Val) -> bool
            reads {} ensures { result }
        {
            let raw = Vec::from_array(&e, [word]);
            let values = Vec::<bool>::from_val(&e, &&raw);
            let mut it = values.try_iter();
            let first = it.next().unwrap();
            if first.is_err() { true } else { first.unwrap() == bool::from_val(&e, &word) }
        }
    }"#;
    model(source);
    for false_claim in [
        source.replace("is_err() { true }", "is_err() { false }"),
        source.replace("== bool", "!= bool"),
    ] {
        assert!(rejected(&false_claim).contains("ensures"));
    }
}

#[test]
fn qualified_unwrap_validates_the_actual_result_and_keeps_both_ends_fused() {
    let body = r#"use soroban_sdk::iter::{UnwrappedEnumerable as Checked, UnwrappedIter as Cursor};
    #[contractimpl] impl Test {
        pub fn ends(e: Env) -> (u32, u32, u32)
            reads {} ensures { result == (3u32, 7u32, 0u32) }
        {
            let items = Vec::from_array(&e, [3u32, 7]);
            let mut it: Cursor<_, u32, ConversionError> =
                <_ as Checked<_, u32, _>>::unwrapped(items.try_iter());
            let first = it.next().unwrap();
            let last = it.next_back().unwrap();
            assert!(it.next_back().is_none() && it.next().is_none());
            (first, last, it.len() as u32)
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("3u32, 7u32", "7u32, 3u32")).contains("ensures"));
    model(&body.replace(
        "<_ as Checked<_, u32, _>>",
        "Checked::<_, u32, ConversionError>",
    ));
    model(&body.replace(
        "<_ as Checked<_, u32, _>>::unwrapped(items.try_iter())",
        "items.try_iter().unwrapped()",
    ));
}

#[test]
fn qualified_unwrap_respects_map_normalization_and_vector_errors() {
    model(
        r#"use soroban_sdk::iter::{UnwrappedEnumerable, UnwrappedIter};
    #[contractimpl] impl Test {
        pub fn entry(xs: Map<u32, u32>) -> bool
            reads {} ensures { result == !xs.is_empty() }
        {
            let mut cursor: UnwrappedIter<_, (u32, u32), ConversionError> =
                soroban_sdk::iter::UnwrappedEnumerable::unwrapped(xs.try_iter());
            cursor.next().is_some()
        }
        pub fn word(xs: Vec<u64>) -> bool
            reads {} ensures { result == !xs.is_empty() }
        {
            let mut cursor: UnwrappedIter<_, u64, Error> =
                UnwrappedEnumerable::unwrapped(xs.try_iter());
            cursor.next().is_some()
        }
    }"#,
    );
}

#[test]
fn qualified_unwrap_traps_only_when_a_malformed_item_is_pulled() {
    let body = r#"use soroban_sdk::iter::UnwrappedEnumerable;
    #[contractimpl] impl Test {
        pub fn consume(e: Env, bad: bool) -> u32
            reads {} traps_if { bad } ensures { result == 11 }
        {
            let raw = Vec::from_array(&e, [Val::from_u32(11).to_val(), Val::TRUE.to_val()]);
            let items = Vec::<u32>::from_val(&e, &&raw);
            let mut it = UnwrappedEnumerable::unwrapped(items.try_iter());
            let first = it.next().unwrap();
            if bad { it.next().unwrap() } else { first }
        }
    }"#;
    model(body);
    assert!(rejected(&body.replace("traps_if { bad }", "traps_if { !bad }")).contains("traps_if"));
}

#[test]
fn qualified_unwrap_rejects_bad_generics_and_cursor_initializers() {
    for (annotation, source, expected) in [
        (
            "UnwrappedIter",
            "xs.try_iter().unwrapped()",
            "use UnwrappedIter",
        ),
        ("UnwrappedIter<_, u32, _>", "42", "initializer"),
        (
            "UnwrappedIter<_, u32, _>",
            "xs.try_iter().unwrapped().take(1)",
            "outer unwrapped",
        ),
        (
            "UnwrappedIter<_, u64, _>",
            "xs.try_iter().unwrapped()",
            "unwrapped expected",
        ),
        (
            "UnwrappedIter<_, u32, Error>",
            "xs.try_iter().unwrapped()",
            "unwrapped expected",
        ),
        (
            "UnwrappedIter<_, _, _>",
            "UnwrappedEnumerable::<_,u32>::unwrapped(xs.try_iter())",
            "three iterator arguments",
        ),
        (
            "UnwrappedIter<_, _, _>",
            "<u32 as UnwrappedEnumerable<_,u32,_>>::unwrapped(xs.try_iter())",
            "infer the UnwrappedEnumerable receiver",
        ),
        (
            "UnwrappedIter<_, _, _>",
            "UnwrappedEnumerable::unwrapped::<u32>(xs.try_iter())",
            "infer the UnwrappedEnumerable receiver",
        ),
        (
            "UnwrappedIter<_, _, _>",
            "UnwrappedEnumerable::<_,u32,_>::unwrapped(xs.iter())",
            "iterator of Result",
        ),
    ] {
        let msg = error(&format!("use soroban_sdk::iter::{{UnwrappedEnumerable, UnwrappedIter}}; #[contractimpl] impl Test {{ pub fn run(xs: Vec<u32>) {{ let mut it: {annotation} = {source}; }} }}"));
        assert!(msg.contains(expected), "{source} {msg}");
    }
}

#[test]
fn double_ended_pulls_use_a_single_remaining_interval_and_decode_lazily() {
    let body = r#"
    #[contractimpl] impl Test {
        pub fn endpoints(e: Env) -> (u32, u32, u32, u32)
            reads {} ensures { result == (19u32, 3u32, 7u32, 0u32) }
        {
            let items = Vec::from_array(&e, [3u32, 7, 19]);
            let mut it = items.iter();
            let last = it.next_back().unwrap();
            let first = it.next().unwrap();
            let (remaining, high) = it.size_hint();
            assert!(remaining == 1 && high == Some(1usize));
            let middle = it.next_back().unwrap();
            assert!(it.next().is_none() && it.next_back().is_none());
            (last, first, middle, it.len() as u32)
        }
    }"#;
    model(body);
    let msg = rejected(&body.replace("19u32, 3u32", "3u32, 19u32"));
    assert!(msg.contains("ensures"), "{msg}");
    model(
        r#"use soroban_sdk::iter::UnwrappedEnumerable;
        #[contractimpl] impl Test {
            pub fn try_ends(items: Vec<u32>) -> (bool, bool, u32)
                reads {} ensures { result.0 == !items.is_empty() && result.1 == (items.len() > 1) }
                ensures { result.2 == items.len().saturating_sub(2) }
            {
                let mut it = items.try_iter().unwrapped();
                let first = it.next();
                let last = it.next_back();
                (first.is_some(), last.is_some(), it.len() as u32)
            }
            pub fn empty(e: Env) -> bool reads {} ensures { result } {
                let buf = Bytes::new(&e);
                let mut it = buf.into_iter();
                it.next_back().is_none() && it.next().is_none() && it.len() == 0
            }
            pub fn single(e: Env, a: u32) -> u32 reads {} ensures { result == a } {
                let items = Vec::from_array(&e, [a]);
                let mut it = items.iter();
                let value = it.next_back().unwrap();
                assert!(it.next_back().is_none() && it.next().is_none());
                value
            }
        }"#,
    );
}

#[test]
fn cloning_copies_the_current_interval_without_replaying_source_effects() {
    let body = r#"
        use soroban_sdk::iter::UnwrappedEnumerable;
        #[contractimpl] impl Test {
            pub fn split() -> (u32, u32, u32, u32, u32)
                reads {} ensures { result == (1u32, 4u32, 6u32, 5u32, 4u32) }
            {
                let mut calls = 0u32;
                let mut stream = ({ calls += 1; [2u32,4,5,6,9] })
                    .into_iter().map(|x| Ok::<u32, u32>(x)).unwrapped();
                assert!(stream.next() == Some(2u32));
                assert!(stream.next_back() == Some(9u32));
                let mut snapshot = stream.clone();
                assert!(snapshot.clone().next_back() == Some(6u32));
                assert!(snapshot.clone().sum::<u32>() == 15);
                let a = stream.next().unwrap();
                let b = snapshot.next_back().unwrap();
                let mut copy = snapshot.clone();
                let c = snapshot.next_back().unwrap();
                let d = copy.next().unwrap();
                assert!(snapshot.len() == 1 && stream.len() == 2 && copy.len() == 1);
                assert!(copy.next() == Some(5u32) && copy.next_back().is_none());
                let mut done = copy.clone();
                assert!(done.next_back().is_none() && done.len() == 0);
                (calls, a, b, c, d)
            }
        }"#;
    model(body);
    let wrong = rejected(&body.replace("6u32, 5u32, 4u32", "6u32, 5u32, 5u32"));
    assert!(wrong.contains("ensures"), "{wrong}");
}

#[test]
fn reverse_visits_only_consumed_items_and_snapshots_move_captures() {
    model(
        r#"#[contractimpl] impl Test {
            pub fn order() -> u32 reads {} ensures { result == 413 } {
                let mut seen = 0u32;
                let mut it = [1u32,2,3,4].iter().copied()
                    .inspect(|n| seen = seen * 10 + *n).rev();
                let n = it.len();
                assert!(n == 4 && it.next() == Some(4u32));
                assert!(it.next_back() == Some(1u32));
                assert!(it.next() == Some(3u32));
                seen
            }
            pub fn forks() -> (u32, u32, u32)
                reads {} ensures { result == (12u32, 13u32, 22u32) }
            {
                let mut state = 0u32;
                let mut it = [1u32,2,3].into_iter().map(move |n| {
                    state += 1;
                    if n == 1 { 0 } else { (state - 1) * 10 + n }
                });
                assert!(it.next() == Some(0u32));
                let mut other = it.clone();
                let a = it.next().unwrap();
                let b = other.next_back().unwrap();
                let c = other.next().unwrap();
                (a, b, c)
            }
        }"#,
    );
}

#[test]
fn clones_reject_borrowed_writes_or_unsupported_cursor_state() {
    for (source, message) in [
        ("let mut effects = 0u32; let it = [1u32].into_iter().inspect(|_| effects += 1); let x = it.clone();", "borrowed capture"),
        ("let it = [1u32].into_iter().filter(|_| true); let x = it.clone();", "indexed collection"),
        ("let mut it = [1u32].into_iter().take(1); let _ = it.next_back();", "traverse a named iterator"),
        ("let mut it = (1u32..4).map(|v| v); let _ = it.next_back();", "traverse a named iterator"),
        ("let mut it = [1u32].into_iter(); let x = it.iter().next();", "traverse a named iterator"),
        ("let mut it = [1u32].into_iter().peekable(); let x = it.clone();", "indexed collection"),
        ("let mut data = [1u32, 2]; let it = data.iter_mut().map(|n| *n); let x = it.clone();", "indexed collection"),
    ] {
        let msg = error(&format!("#[contractimpl] impl Test {{ pub fn run() {{ {source} }} }}"));
        assert!(msg.contains(message), "{source}: {msg}");
    }
}
