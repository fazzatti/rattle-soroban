use super::Pair;

#[test]
fn disabled_log_and_debug_assertions_do_not_even_evaluate_their_arguments() {
    let p = Pair::new("diagnostics");
    p.returns("quiet", (0u32,), false);
    p.returns("quiet", (1u32,), false);
    p.returns("quiet", (2u32,), false);
}

#[test]
fn direct_logs_add_keeps_argument_side_effects() {
    let p = Pair::new("diagnostics");
    p.returns("direct", (7u32,), 7u32);
    p.returns("quiet", (8u32,), true);
}

#[test]
fn named_message_and_borrowed_words_keep_direct_and_macro_effects_separate() {
    let p = Pair::new("diagnostics");
    p.returns("observe", (u32::MAX,), (12u32, false));
    p.returns("quiet", (0u32,), false);
    p.returns("direct", (7u32,), 7u32);
    p.returns("observe", (3u32,), (12u32, true));
}

#[test]
fn matching_values_pass_the_active_release_assertions() {
    let p = Pair::new("diagnostics");
    p.returns("check", (9u32, 9u32), 9u32);
    p.returns("quiet", (0u32,), true);
}

#[test]
fn failing_assert_eq_rolls_back_the_argument_write() {
    let p = Pair::new("diagnostics");
    p.rejects("check", (5u32, 4u32));
    p.returns("quiet", (0u32,), false);
}

#[test]
fn failing_assert_ne_rolls_back_the_earlier_write() {
    let p = Pair::new("diagnostics");
    p.rejects("check", (0u32, 0u32));
    p.returns("quiet", (0u32,), false);
}

#[test]
fn panic_has_the_same_host_error_as_rust() {
    let p = Pair::new("diagnostics");
    p.rejects("stop", (0u32,));
    p.returns("stop", (27u32,), 27u32);
}
