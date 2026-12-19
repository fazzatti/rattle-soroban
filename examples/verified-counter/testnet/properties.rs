//! Handwritten transition rules for the deployed increment counter. These
//! obligations do not consult the source clauses or the exported manifest.
use rattle_soroban::verifier::{
    canonical, counterexample, decode, digest, pack, satisfiable, smt_query, solver_for, Outcome,
    Result, Slot, Storage,
};
use std::{fs, path::Path};
use z3::ast::{Bool, BV};

const COUNT: u64 = 175350020366; // small Soroban symbol "count"

fn holds(name: &str, before: &Slot, state: &Outcome) -> Bool {
    let old = before
        .present
        .ite(&before.raw.extract(63, 32), &BV::from_u64(0, 32));
    let malformed = Bool::and(&[&before.present, &canonical(&before.raw).not()]);
    let must_trap = if name == "get" {
        malformed
    } else {
        Bool::or(&[malformed, old.eq(u32::MAX as u64)])
    };
    let mut rules = vec![state.accesses_ok.clone()];
    match &state.result {
        None => {
            rules.push(must_trap);
            rules.push(Bool::from_bool(state.writes.is_empty()));
        }
        Some(result) if name == "get" => {
            rules.push(must_trap.not());
            rules.push(Bool::from_bool(state.writes.is_empty()));
            rules.push(result.eq(pack(&old)));
        }
        Some(result) => {
            let next = old.bvadd(1u64);
            let stored = &state.slots[&COUNT];
            rules.extend([
                must_trap.not(),
                next.bvugt(&old),
                Bool::from_bool(state.writes == [COUNT]),
                stored.present.clone(),
                stored.raw.eq(pack(&next)),
                result.eq(&stored.raw),
            ]);
        }
    }
    Bool::and(&rules)
}

pub fn prove(wasm: &[u8], output: Option<&Path>) -> Result<()> {
    let module = decode(wasm, &[("get", &[]), ("increment", &[])])?;
    let before = Slot {
        present: Bool::new_const("present"),
        raw: BV::new_const("stored", 64),
    };
    let storage = Storage::from([(COUNT, before.clone())]);
    let hash = digest(wasm);
    let mut queries = Vec::new();
    for name in ["get", "increment"] {
        let paths = module.paths(name, &[], &storage)?;
        let violation = counterexample(&paths, |s| holds(name, &before, s));
        let solver = solver_for(&violation)?;
        let query = smt_query(&solver, name, &hash);
        if satisfiable(&solver, name)? {
            let model = solver.get_model().ok_or("missing model")?;
            let present = model
                .eval(&before.present, true)
                .and_then(|v| v.as_bool())
                .ok_or("missing presence bit")?;
            let example = if present {
                let raw = model
                    .eval(&before.raw, true)
                    .and_then(|v| v.as_u64())
                    .ok_or("missing raw value")?;
                format!("raw=0x{raw:016x}")
            } else {
                "absent".into()
            };
            return Err(format!("{name}: counterexample ({example})").into());
        }
        println!("{name}: UNSAT, {} symbolic paths", paths.len());
        queries.push((name, query));
    }
    if let Some(dir) = output {
        fs::create_dir_all(dir)?;
        for (name, query) in queries {
            fs::write(dir.join(format!("{name}.smt2")), query)?;
        }
    }
    println!("PASS: default zero, read purity, checked increment, exact writes, return/state agreement and traps before writes");
    Ok(())
}
