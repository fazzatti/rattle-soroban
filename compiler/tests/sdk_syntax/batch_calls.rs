//! Verify the complete call trace of a batch over two independent vectors.
use rattle_soroban::{compile, compile_unverified, verifier::verify};

const SOURCE: &str = include_str!("../fixtures/batch_calls.rt");

fn refuse(src: &str) -> String {
    match compile(src, true) {
        Err(error) => error.to_string(),
        Ok(program) => verify(&program.wasm, &program.checks.unwrap().contracts, None)
            .unwrap_err()
            .to_string(),
    }
}

#[test]
fn each_scan_uses_both_current_positions_without_a_batch_limit() {
    let verified = compile(SOURCE, true).unwrap();
    let checks = verified.checks.unwrap();
    assert_eq!(verified.wasm, compile_unverified(SOURCE).unwrap().wasm);
    assert!(checks.rattle_source.contains("each_frame_dispatch"));
    verify(&verified.wasm, &checks.contracts, None).unwrap();

    for (find, mutation) in [
        ("job.need <= ticket.capacity", "job.need < ticket.capacity"),
        ("&job.id, &ticket.id", "&ticket.id, &job.id"),
        ("need <= offers", "need > offers"),
        ("offers.get_unchecked(j).id", "offers.get_unchecked(i).id"),
    ] {
        let changed = SOURCE.replace(find, mutation);
        assert_ne!(changed, SOURCE);
        let err = refuse(&changed);
        assert!(
            err.contains("Verification failed")
                && err.contains("Iteration i")
                && err.contains("Candidate j"),
            "{find}: {err}"
        );
    }
}

#[test]
fn rejecting_a_candidate_must_leave_it_in_the_pool_for_the_next_scan() {
    for (find, mutation) in [
        ("pool.remove(k)", "pool.remove(0)"),
        (
            "if job.need <= ticket.capacity",
            "assert!(k < 3u32); if job.need <= ticket.capacity",
        ),
        ("pool.remove(k);", ""),
        ("break;", "continue;"),
        ("if client.try_assign", "if !client.try_assign"),
        ("if job.need <= ticket.capacity", "if job.need < job.need"),
        ("pool.get(k)", "pool.get(0)"),
        (
            "let mut pool = offers;",
            "let mut pool = offers; pool.remove(0);",
        ),
        ("0..pool.len()", "1..pool.len()"),
        ("requests.iter()", "requests.iter().rev()"),
        ("pool.remove(k);", "pool.remove(k); pool.remove(k);"),
        (
            "let ticket = pool",
            "e.storage().instance().set(&2u32,&3u32); let ticket = pool",
        ),
    ] {
        let changed = SOURCE.replace(find, mutation);
        assert_ne!(changed, SOURCE);
        let err = refuse(&changed);
        assert!(
            err.contains("loop induction")
                || err.contains("consume_on_success")
                || err.contains("a batch step")
                || err.contains("no reachable pair"),
            "{find} -> {mutation}: {err}"
        );
    }
}

#[test]
fn malformed_pair_frames_cannot_introduce_aliases_or_hide_extra_obligations() {
    for (find, mutation) in [
        ("reads {}", "reads {} requires {false}"),
        ("reads {}", "reads {instance[0u32]}"),
        ("#[consume_on_success]", "#[consume_on_success(false)]"),
        ("for j in", "for i in"),
        ("for j in", "for desk in"),
        ("0..offers.len()", "0..requests.len()"),
        ("0..requests.len()", "0..desk.len()"),
        ("0..offers.len()", "1..offers.len()"),
        (
            "if requests.get_unchecked(i).need <= offers.get_unchecked(j).capacity {",
            "{",
        ),
        ("&desk).try_assign(", "&desk).assign("),
    ] {
        let changed = SOURCE.replacen(find, mutation, 1);
        assert_ne!(changed, SOURCE);
        let err = refuse(&changed);
        assert!(
            err.contains("batch calls")
                || err.contains("consume_on_success")
                || err.contains("fresh immutable index"),
            "{find} -> {mutation}: {err}"
        );
    }
}
