//! A bounded SDK Vec::extend consumes typed values from one persistent
//! handle and threads another handle through push_back. The script is
//! independent of the compiler's iterator lowering and collection model.
use super::*;

#[path = "vector_extend/slice.rs"]
mod slice;
#[path = "vector_extend/snapshots.rs"]
mod snapshots;

fn disagreement(element: &str, body: &str) -> Bool {
    let bytes = compile(
        &format!("dst:Vec<{element}>,src:Vec<{element}>"),
        &format!("Vec<{element}>"),
        body,
    );
    let module = Module::with_imports(&bytes, &[("v", "3", 1), ("v", "1", 2), ("v", "6", 2)]);
    let [dst, src] = ["destination", "source"].map(|name| BV::new_const(name, 64));
    let valid = Bool::and(&[
        dst.extract(31, 0).eq(u32v(75)),
        src.extract(31, 0).eq(u32v(75)),
    ]);
    // Host length and object results respect their SDK types. A lazy
    // element read can return any Val, including an invalid u32 payload.
    let n = BV::new_const("item count", 32);
    let mut replies = vec![Reply {
        import: 0,
        word: n.concat(u32v(4)),
        trap: Bool::new_const("length failed"),
    }];
    // The compact loop evaluator symbolically visits the body once
    // more at the final guard. Supply arbitrary responses for both
    // operations there and independently prove neither call is enabled.
    for i in 0..3 {
        replies.push(Reply {
            import: 1,
            word: BV::new_const(format!("item {i}"), 64),
            trap: Bool::new_const(format!("read {i} failed")),
        });
        replies.push(Reply {
            import: 2,
            word: handle(&format!("updated {i}")),
            trap: Bool::new_const(format!("append {i} failed")),
        });
    }
    let (actual, events) = module.scripted("run", &[dst.clone(), src.clone()], &replies);
    let mut wrong = vec![differs(&events[0], &valid, std::slice::from_ref(&src))];
    let mut live = Bool::and(&[valid, replies[0].trap.not()]);
    let mut result = dst;
    let mut successes = vec![Bool::and(&[live.clone(), n.eq(u32v(0))])];
    for i in 0..2 {
        let read = 1 + 2 * i as usize;
        let push = read + 1;
        let item = &replies[read].word;
        live = Bool::and(&[live, n.bvugt(u32v(i))]);
        wrong.push(differs(&events[read], &live, &[src.clone(), pack(i)]));
        live = Bool::and(&[live, replies[read].trap.not(), tagged(item)]);
        wrong.push(differs(
            &events[push],
            &live,
            &[result.clone(), item.clone()],
        ));
        live = Bool::and(&[live, replies[push].trap.not()]);
        let done = n.eq(u32v(i + 1));
        successes.push(Bool::and(&[live.clone(), done]));
        result = n.bvugt(u32v(i)).ite(&replies[push].word, &result);
    }
    // If n exceeds the bound, both appends can execute but the final
    // guard must trap. The caller never receives a truncated vector.
    wrong.push(events[5].enabled.clone());
    wrong.push(events[6].enabled.clone());
    wrong.push(inequivalence(
        actual,
        Outcome {
            word: result,
            trap: Bool::or(&successes).not(),
        },
    ));
    Bool::or(&wrong)
}

const EXTEND: &str = "let mut out=dst; #[bounded(2)] out.extend(&src); out";

#[test]
fn two_item_extension_checks_every_typed_read_and_threads_the_updated_handle() {
    unsat("SDK Vec::extend", disagreement("u32", EXTEND));
}

#[test]
fn skipping_the_item_check_or_swapping_the_vectors_changes_the_trace() {
    let swapped = "let mut out=src; #[bounded(2)] out.extend(&dst); out";
    for (element, body) in [("Val", EXTEND), ("u32", swapped)] {
        assert_eq!(
            solver_for(disagreement(element, body)).check(),
            SatResult::Sat
        );
    }
}
