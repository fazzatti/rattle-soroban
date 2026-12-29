//! Verify the public contract observations and reject plausible off-by-one
//! implementations through the same compiler and Wasm replay entry points.
use crate::{compile, compile_unverified, contract, diagnostic, model, proof_error, verify};

#[test]
fn reversed_capacity_guard_still_dispatches_an_exact_fit() {
    let original = include_str!("../fixtures/batch_calls.rt");
    // Change only the implementation. Keep the declared call trace in
    // request order so agreement depends on comparing both current items.
    let source = original.replace("job.need <= ticket.capacity", "ticket.capacity >= job.need");
    assert_ne!(original, source);
    let module = compile(&source, true).unwrap();
    assert_eq!(module.wasm, compile_unverified(&source).unwrap().wasm);
    let checks = module.checks.unwrap();
    assert!(checks.rattle_source.contains("each_frame_dispatch"));
    verify(&module.wasm, &checks.contracts, None).unwrap();

    let strict = source.replace("ticket.capacity >= job.need", "ticket.capacity > job.need");
    let bad = compile(&strict, true).unwrap();
    let error = verify(&bad.wasm, &bad.checks.unwrap().contracts, None)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("Verification failed")
            && error.contains("Iteration i")
            && error.contains("Candidate j"),
        "{error}"
    );
}

fn check_and_refute(source: &str, observation: &str, wrong: &str) {
    model(source);
    let mutant = source.replacen(observation, wrong, 1);
    assert_ne!(source, mutant);
    let error = proof_error(&mutant);
    assert!(error.contains("ensures"), "{error}");
}

#[test]
fn zip_keeps_a_present_void_word_and_rejects_a_missing_right_operand() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn read(e: Env) -> bool reads {} ensures { result } {
                let words = Vec::from_array(&e, [Val::VOID.to_val()]);
                let present = Some(41u32).zip(words.get(0));
                let missing = Some(41u32).zip(words.get(1));
                let pair = present.unwrap();
                pair.0 == 41 && pair.1.is_void() && missing.is_none()
            }
        }"#;
    check_and_refute(source, "missing.is_none()", "missing.is_some()");
}

#[test]
fn a_missing_word_stops_scan_but_filter_map_skips_it() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn read(e: Env) -> bool reads {} ensures { result } {
                let words = Vec::from_array(&e, [Val::VOID.to_val()]);
                let mut scans = 0u32;
                let mut filters = 0u32;
                let indices = [0u32, 1, 0];
                let prefix = indices.into_iter().scan(0u32, |state, i| {
                    *state += 1;
                    scans = *state;
                    words.get(i)
                }).filter(|v| v.is_void()).count();
                let all = indices.into_iter().filter_map(|i| {
                    filters += 1;
                    words.get(i)
                }).filter(|v| v.is_void()).count();
                prefix == 1 && scans == 2 && all == 2 && filters == 3
            }
        }"#;
    check_and_refute(source, "scans == 2", "scans == 3");
}

#[test]
fn find_map_stops_at_a_void_word_after_an_absent_index() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn first(e: Env) -> bool reads {} ensures { result } {
                let words = Vec::from_array(&e, [Val::VOID.to_val()]);
                let mut probes = 0u32;
                let hit = [1u32, 0, 0].into_iter().find_map(|i| {
                    probes += 1;
                    words.get(i)
                });
                hit.is_some() && hit.unwrap().is_void() && probes == 2
            }
        }"#;
    check_and_refute(source, "probes == 2", "probes == 3");
}

#[test]
fn a_rejected_lookup_keeps_the_edited_index_until_a_present_void_consumes_it() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn retry(e: Env) -> bool reads {} ensures { result } {
                let words = Vec::from_array(&e, [Val::VOID.to_val()]);
                let mut q = [1u32, 7].into_iter().peekable();
                let miss: Option<Val> = q.next_if_map_mut(|index| {
                    let word = words.get(*index);
                    *index = 0;
                    word
                });
                let kept = q.peek().copied();
                let hit: Option<Val> = q.next_if_map_mut(|index| words.get(*index));
                miss.is_none() && kept == Some(0u32) && hit.is_some()
                    && hit.unwrap().is_void() && q.next() == Some(7u32) && q.next().is_none()
            }
        }"#;
    check_and_refute(source, "kept == Some(0u32)", "kept == Some(1u32)");
}

#[test]
fn a_cloned_cursor_relocates_loop_locals_and_snapshots_its_running_total() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn totals(e: Env) -> (u32, u32, u32, u32, u32) reads {}
                ensures { result == (3u32, 9u32, 4u32, 10u32, 10u32) }
            {
                let items = Vec::from_array(&e, [2u32, 1, 3]);
                let mut total = 0u32;
                let mut it = items.iter().map(move |n| {
                    let mut left = n;
                    #[bounded(32)] while left > 0 {
                        total += left;
                        left -= 1;
                    }
                    total
                });
                let first = it.next().unwrap();
                let mut fork = it.clone();
                (first, it.next_back().unwrap(), fork.next().unwrap(),
                    it.next().unwrap(), fork.next_back().unwrap())
            }
        }"#;
    check_and_refute(source, "9u32, 4u32", "9u32, 10u32");

    // The native loop is valid without proof obligations. A write to a
    // borrowed capture inside either loop form still makes cloning invalid.
    let native = source.replace("#[bounded(32)] ", "");
    let wasm = compile_unverified(&contract(&native)).unwrap().wasm;
    wasmparser::Validator::new().validate_all(&wasm).unwrap();
    for code in [source, &native] {
        let message = diagnostic(&code.replace("move |n|", "|n|"));
        assert!(message.contains("mutates a borrowed capture"), "{message}");
    }
}

#[test]
fn map_err_distinguishes_the_same_error_word_in_both_local_result_arms() {
    let source = r#"
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn translate(reject: bool) -> bool reads {} ensures { result } {
                let code = Error::from_contract_error(9);
                let original: Result<Val, Error> =
                    if reject { Err(code) } else { Ok(code.to_val()) };
                let mut calls = 0u32;
                let mapped: Result<Val, Error> = original.map_err(|e| {
                    calls += 1;
                    Error::from_contract_error(e.get_code() + 1)
                });
                if reject {
                    calls == 1 && mapped.is_err() && mapped.unwrap_err().get_code() == 10
                } else {
                    calls == 0 && mapped.is_ok() && mapped.unwrap().shallow_eq(&code.to_val())
                }
            }
        }"#;
    check_and_refute(source, "get_code() == 10", "get_code() == 9");
}

#[test]
fn owned_utf8_views_order_equal_prefix_and_multibyte_keys_inclusively() {
    let source = r#"
        extern crate alloc;
        use alloc::string::String;
        #[contract] pub fn order() -> bool ensures { result } {
            let prefix = String::from("é");
            let equal = String::from("é");
            let longer = String::from("éclair");
            let ascii = String::from("z");
            prefix.as_str() <= equal.as_str() && prefix.as_str() >= equal.as_str()
                && prefix.as_str() <= longer.as_str() && !(prefix.as_str() >= longer.as_str())
                && prefix.as_str() >= ascii.as_str() && !(prefix.as_str() <= ascii.as_str())
        }"#;
    check_and_refute(
        source,
        "prefix.as_str() <= equal.as_str()",
        "prefix.as_str() < equal.as_str()",
    );
}

#[test]
fn equal_excluded_keys_trap_only_when_searching_a_tree_with_a_root() {
    let source = r#"
        use alloc::collections::BTreeMap;
        use core::ops::Bound::Excluded;
        #[contract] pub fn window(tie: bool) -> bool
            traps_if { tie } ensures { result }
        {
            let empty = BTreeMap::<u32, u32>::new();
            let none = #[bounded(1)] empty.range((Excluded(1), Excluded(1))).count();
            let prices = BTreeMap::from([(1u32, 10u32), (2, 20), (3, 30)]);
            let upper = if tie { 1u32 } else { 3u32 };
            let mut sum = 0u32;
            #[bounded(3)] for (_, &price) in prices.range((Excluded(1), Excluded(upper))) {
                sum += price;
            }
            none == 0 && sum == 20
        }"#;
    check_and_refute(source, "sum == 20", "sum == 50");
    let failure = proof_error(&source.replace("traps_if { tie }", "traps_if { !tie }"));
    assert!(failure.contains("traps_if"), "{failure}");
}

#[test]
fn explicit_prng_width_preserves_half_open_bounds_and_rejects_an_unsupported_width() {
    let source = r#"
        #[contract] pub struct Draw;
        #[contractimpl] impl Draw {
            pub fn choose(e: Env, lo: u64, hi: u64) -> u64
                reads {} traps_if { lo >= hi }
                ensures { result >= lo && result < hi }
            {
                e.prng().gen_range::<u64>(lo..hi)
            }
        }"#;
    // Any valid sample can equal the lower endpoint, including when
    // there is exactly one legal draw. No particular random stream is assumed.
    check_and_refute(source, "result >= lo", "result > lo");
    let failure = diagnostic(&source.replace("gen_range::<u64>", "gen_range::<u32>"));
    assert!(
        failure.contains("PRNG") && failure.contains("gen_range"),
        "{failure}"
    );
}

#[test]
fn consuming_a_byte_buffer_keeps_the_endpoint_captured_at_extend() {
    let source = r#"
        extern crate alloc;
        #[contract] pub fn packet() -> (u32, u32)
            ensures { result == (234u32, 6u32) }
        {
            let mut end = 5u8;
            let mut bytes = alloc::vec::Vec::<u8>::new();
            bytes.extend(2u8..end);
            end = 6;
            let mut trace = 0u32;
            #[bounded(4)] for byte in bytes {
                trace = trace * 10 + byte as u32;
            }
            (trace, end as u32)
        }"#;
    // Reading the new endpoint at the consuming loop would also yield 5.
    check_and_refute(source, "234u32", "2345u32");
}

#[test]
fn sdk_constructor_lengths_widen_from_u32_but_local_lengths_are_usize() {
    let source = r#"
        extern crate alloc;
        #[contract] pub struct Reader;
        #[contractimpl] impl Reader {
            pub fn widths(e: Env) -> (u64, u64, u64, u64)
                reads {} ensures { result == (4u64, 3u64, 1u64, 2u64) }
            {
                let bytes = u64::from(BytesN::<4>::from_array(&e, &[0u8, 1, 2, 3]).len());
                let rows = u64::from(Vec::from_array(&e, [8u32, 9, 10]).len());
                let keys = u64::from(Map::from_array(&e, [(1u32, 8u32)]).len());
                let text = u64::from(String::from_str(&e, "é").len());
                (bytes, rows, keys, text)
            }
        }"#;
    check_and_refute(source, "1u64, 2u64", "1u64, 1u64");
    let local = source.replace(
        "Vec::from_array(&e, [8u32, 9, 10])",
        "alloc::vec::Vec::from([8u32, 9, 10])",
    );
    let failure = diagnostic(&local);
    assert!(
        failure.contains("usize") && failure.contains("u64"),
        "{failure}"
    );
}

#[test]
fn repeated_macro_arguments_update_the_same_slot_exactly_once_in_order() {
    let source = r#"
        macro_rules! sum {
            ($first:expr $(; $rest:expr)+) => { $first $(+ $rest)+ }
        }
        macro_rules! sequence {
            ($($digit:expr);+) => {{
                let mut value = 0u32;
                $(value = value * 10 + $digit;)+
                value
            }}
        }
        fn note(e: &Env, key: u32, digit: u32) -> u32 {
            let log = e.storage().temporary();
            let prev = log.get::<_, u32>(&key).unwrap();
            log.set(&key, &(prev * 10 + digit));
            digit
        }
        #[contract] pub struct Journal;
        #[contractimpl] impl Journal {
            pub fn record(e: Env, key: u32) -> (u32, u32)
                reads { temporary[key] } modifies { temporary[key] }
                ensures { result == (6u32, 45u32) && temporary[key] == Some(12345u32) }
            {
                e.storage().temporary().set(&key, &0u32);
                let total = sum!(note(&e,key,1); note(&e,key,2); note(&e,key,3));
                let tail = sequence!(note(&e,key,4); note(&e,key,5));
                (total, tail)
            }
        }"#;
    // The swap preserves both return values. Only the storage trace differs.
    check_and_refute(
        source,
        "note(&e,key,1); note(&e,key,2)",
        "note(&e,key,2); note(&e,key,1)",
    );
}
