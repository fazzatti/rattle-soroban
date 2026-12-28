//! A split exits on a matching separator. A neighboring pair ends a
//! group when it stops matching. Count evaluations up to that exact edge.
use super::*;
use wasmparser::{Operator as W, Parser, Payload};

fn flip_test(bytes: &[u8], inverted: bool) -> Vec<u8> {
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            let ops = body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            for window in ops.windows(2 + usize::from(inverted)) {
                if matches!(window[0].0, W::I64Eq)
                    && (!inverted || matches!(window[1].0, W::I32Eqz))
                    && matches!(window.last().unwrap().0, W::BrIf { relative_depth: 2 })
                {
                    sites.push(window[0].1);
                }
            }
        }
    }
    assert_eq!(sites.len(), 1);
    let mut changed = bytes.to_vec();
    assert_eq!(changed[sites[0]], 0x51);
    changed[sites[0]] = 0x52;
    changed
}

#[test]
fn discarded_scans_stop_on_the_first_selected_edge_in_both_directions() {
    let xs = args();
    let [a, b, n] = &xs;
    for (groups, chain, visits) in [
        (
            false,
            "split(|v|{calls+=1;*v==n})",
            a.eq(n).ite(&u32v(1), &b.eq(n).ite(&u32v(2), &u32v(3))),
        ),
        (
            true,
            "chunk_by(|x,y|{calls+=1;*x==*y})",
            a.eq(b).ite(&u32v(2), &u32v(1)),
        ),
    ] {
        let bytes = kernel(
            "u32",
            &format!("let data=[a,b,n];let mut calls=0u32;let _=data.{chain}.next();calls"),
        );
        let mismatch = |wasm: &[u8]| {
            inequivalence(
                Module::parse(wasm).run("run", &xs),
                Outcome {
                    word: visits.concat(u32v(4)),
                    trap: valid(&xs).not(),
                },
            )
        };
        require_unsat(chain, memory_solver_for(mismatch(&bytes)));
        let wrong = flip_test(&bytes, groups);
        let solver = memory_solver_for(Bool::and(&[valid(&xs), mismatch(&wrong)]));
        assert_eq!(solver.check(), SatResult::Sat);
        let model = solver.get_model().unwrap();
        let input = xs
            .each_ref()
            .map(|x| model.eval(x, true).unwrap().as_u64().unwrap() as i64);
        let expected = model.eval(&visits, true).unwrap().as_u64().unwrap();
        let word = ((expected << 32) | 4) as i64;
        assert_eq!(fixed::try_replay(&bytes, input).unwrap(), word);
        assert_ne!(fixed::try_replay(&wrong, input).unwrap(), word);
    }
}
