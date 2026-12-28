use super::*;

fn guest() -> Program {
    let mut p =
        crate::soroban::build(include_str!("../compiler_proofs/linear/writebacks.rt")).unwrap();
    crate::soroban::frontend::constants::simplify(&mut p);
    p
}

#[test]
fn fixed_windows_share_a_copy_kernel_and_replay_identical_typed_steps() {
    let mut p = guest();
    let (wasm, layout) = encode(&p).unwrap();
    assert_eq!(layout.imports, 0);
    let mut calls = BTreeSet::new();
    for (m, sites) in p.methods.iter().zip(&layout.sites) {
        let (helper, address) = sites
            .iter()
            .find_map(|s| match s.action {
                Action::Adapter {
                    helper,
                    address: Some(address),
                } if matches!(layout.helpers[helper], Helper::Window(_)) => Some((helper, address)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing writeback in {}", m.name));
        let Binding::Call(callee) = layout.bindings[helper] else {
            panic!("expected a direct call")
        };
        assert_eq!(address.counter.is_some(), m.name == "chunks");
        calls.insert(callee);
    }
    assert_eq!(calls.len(), 1);
    let original: Vec<_> = p.methods.iter().map(|m| m.code.clone()).collect();
    lift::decode(&mut p, &wasm).unwrap();
    for (m, steps) in p.methods.iter().zip(original) {
        assert_eq!(m.code, steps);
    }
}

#[test]
fn isolated_writes_observed_intermediates_and_edited_branches_keep_the_normal_path() {
    let mut p = guest();
    let mut plans = Space::plans(&p);
    Space::prepare_writebacks(&p, &mut plans);
    let m = &p.methods[0];
    let (&slot, write) = plans[0].writebacks.iter().next().unwrap();
    let original = write.original.clone();
    assert_eq!(write.width(), WIDTH);
    let mut uses = vec![(0, 0); m.locals.len()];
    uses[slot as usize] = (2, 1);
    let eligible =
        |code: &Code, usage: &[(u32, u32)]| Writeback::candidate(m, code, usage).is_some();
    assert!(eligible(&original, &uses));
    let mut changed = original.clone();
    if let Step::If(_, no) = &mut changed[3] {
        no.push(Step::Drop);
    }
    assert!(!eligible(&changed, &uses));
    let mut bad = original.clone();
    if let Step::If(yes, _) = &mut bad[3] {
        yes.clear()
    }
    assert!(!eligible(&bad, &uses));
    let mut mismatch = original.clone();
    if let Step::If(yes, _) = &mut mismatch[3] {
        yes[0] = write.args[0].clone();
    }
    assert!(!eligible(&mismatch, &uses));
    uses[slot as usize].0 += 1;
    assert!(!eligible(&original, &uses));
    assert!(write.restore(&mut vec![]).unwrap_err().contains("operands"));
    assert!(plans[0].writeback(&changed).is_none());
    p.methods.truncate(1);
    let (_, layout) = encode(&p).unwrap();
    assert!(!layout
        .helpers
        .iter()
        .any(|h| matches!(h, Helper::Window(_))));
}
