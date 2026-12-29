//! Cross-check ordinary, feature-selected Rust with the separately proved
//! implementation. The CLI built the Rust artifacts using a path dependency.
use super::{arguments, artifacts, metrics, Address, Error, Pair};
use soroban_sdk::{testutils::Address as _, xdr::ScSpecEntry};
use std::{collections::BTreeSet, fs, path::PathBuf};

fn check_runner(p: &Pair) {
    let e = p.env();
    let runner = Address::generate(e);
    let other = Address::generate(e);
    let session = (
        &runner, 58_000u32, 60_000u32, 57_000u32, 92_000u32, 61_000u32,
    );
    p.returns("best", (&runner,), None::<u32>);
    p.rejects("record", session);
    p.returns("best", (&runner,), None::<u32>);
    e.mock_all_auths();
    p.rattle.env.mock_all_auths();
    p.returns("record", session, 60_000u32);
    assert_eq!(e.auths()[0].0, runner);
    p.returns("best", (&runner,), Some(60_000u32));
    p.returns("best", (&other,), None::<u32>);
    // Equal times and slower times cannot replace the best. One zero
    // invalidates a batch even if the other four laps would be faster.
    for (t, code) in [(60_000u32, 2), (60_001, 2), (u32::MAX, 2), (0, 1)] {
        assert_eq!(
            p.compare("record", (&runner, t, t, t, t, t)),
            Err(Error::from_contract_error(code))
        );
    }
    for i in 0..5 {
        let mut laps = [50_000u32; 5];
        laps[i] = 0;
        let [a, b, c, d, f] = laps;
        assert_eq!(
            p.compare("record", (&runner, a, b, c, d, f)),
            Err(Error::from_contract_error(1))
        );
        p.returns("best", (&runner,), Some(60_000u32));
    }
    p.returns(
        "record",
        (&runner, 1u32, u32::MAX, 59_000u32, 59_001u32, 59_000u32),
        59_000u32,
    );
    p.returns("best", (&runner,), Some(59_000u32));
    p.returns("record", (&other, 1u32, 1u32, 1u32, 1u32, 1u32), 1u32);
    p.returns("best", (&other,), Some(1u32));
    p.returns("best", (&runner,), Some(59_000u32));
    println!(
        "{}: best 60000 ms, invalid and slower laps rejected, improved to 59000 ms",
        p.name
    );
}

#[test]
fn rust_workspace_with_two_algorithms_and_verified_guest() {
    let root = artifacts();
    let dir = PathBuf::from(std::env::var_os("RATTLE_PARITY_OBSERVED").expect("run make test-sdk"));
    let rattle = fs::read(root.join("pace.wasm")).unwrap();
    let sort = fs::read(root.join("sort.wasm")).unwrap();
    let rank = fs::read(root.join("rank.wasm")).unwrap();
    assert_ne!(
        sort, rank,
        "changing Cargo features should switch the implementation"
    );
    let port_sort = fs::read(root.join("port-sort.wasm")).unwrap();
    let port_rank = fs::read(root.join("port-rank.wasm")).unwrap();
    assert_ne!(
        port_sort, port_rank,
        "migration must select distinct algorithms"
    );
    let mut exported = BTreeSet::new();
    let mut sizes = metrics::Inventory::default();
    for (name, guest, candidate) in [
        ("sort", &sort, &rattle),
        ("rank", &rank, &rattle),
        ("port-sort", &sort, &port_sort),
        ("port-rank", &rank, &port_rank),
    ] {
        let p = Pair::from_wasm(name, guest, candidate);
        sizes.include(name, guest, candidate);
        // Every order, including ties, over a small alphabet with both
        // unsigned endpoints. Sort independently on the host.
        for mut index in 0usize..3usize.pow(5) {
            let mut laps: [u32; 5] = std::array::from_fn(|_| {
                let n = [0, 1, u32::MAX][index % 3];
                index /= 3;
                n
            });
            let [a, b, c, d, e] = laps;
            laps.sort_unstable();
            p.returns("middle", (a, b, c, d, e), laps[2]);
        }
        check_runner(&p);
        for entry in soroban_spec::read::from_wasm(guest).unwrap() {
            if let ScSpecEntry::FunctionV0(f) = entry {
                let method = f.name.0.to_utf8_string().unwrap();
                let key = format!("{name}.{method}");
                assert!(dir.join(&key).is_file(), "no successful call to {key}");
                assert!(exported.insert(key));
            }
        }
    }
    assert_eq!(exported.len(), 12);
    arguments::report_parameters(&dir, &exported);
    sizes.save_sizes();
    metrics::report(&dir);
}
