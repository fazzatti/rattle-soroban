//! Compare emitted TTL requests with the protocol 30 interface in
//! soroban-env-common 30.0.1 (env.json and storage_type.rs). Storage
//! domains and extension scopes are raw integers. Ledger counts are
//! tagged U32Val words. Host failures are independent symbolic inputs.
use super::{ledger::mismatch, wasm::Reply, *};

fn kernel(parameters: &str, effects: &str, body: &str) -> Vec<u8> {
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        #[contract] pub struct Leases;
        #[contractimpl] impl Leases {{
            pub fn run(e:Env,{parameters}) {effects} {{ {body} }}
        }}"#
    ))
}

fn request(parameters: &str, permission: &str, call: &str) -> Vec<u8> {
    kernel(
        parameters,
        &format!("{permission} {{ {call} }}"),
        &format!("{call};"),
    )
}

fn inputs<const N: usize>(tags: [u32; N]) -> ([BV; N], Bool) {
    let values = std::array::from_fn(|i| BV::new_const(format!("arg_{i}"), 64));
    let valid = Bool::and(
        &values
            .iter()
            .zip(tags)
            .map(|(arg, tag)| arg.extract(31, 0).eq(u32v(tag)))
            .collect::<Vec<_>>(),
    );
    (values, valid)
}

fn ack(import: usize, trap: &Bool) -> Reply {
    Reply {
        import,
        word: word(2),
        trap: trap.clone(),
    }
}

fn completion(actual: Outcome, trap: Bool) -> Bool {
    inequivalence(
        actual,
        Outcome {
            word: word(2),
            trap,
        },
    )
}

// The effect happens exactly once on every well-formed input. Even an
// unsuccessful request must have used the specified arguments.
fn direct(bytes: &[u8], field: &str, args: &[BV], valid: &Bool, expected: &[BV]) -> Bool {
    let fail = Bool::new_const("extension_failed");
    let module = Module::with_imports(bytes, &[("l", field, expected.len())]);
    let (out, trace) = module.scripted("run", args, &[ack(0, &fail)]);
    Bool::or(&[
        mismatch(&trace[0], valid, expected),
        completion(out, Bool::or(&[valid.not(), fail])),
    ])
}

fn keyed(domain: &str, key: &str) -> Vec<u8> {
    request(
        &format!("key:{key},threshold:u32,ledgers:u32"),
        "modifies",
        &format!("e.storage().{domain}().extend_ttl(&key,threshold,ledgers)"),
    )
}

#[test]
fn required_renewal_is_erased_and_the_final_threshold_cannot_move() {
    let call = "e.storage().persistent().extend_ttl(&key,threshold,ledgers)";
    let exact = request("key:Address,threshold:u32,ledgers:u32", "renews", call);
    assert_eq!(exact, keyed("persistent", "Address"));
    unsat("required renewal", keyed_obligation(&exact, 77, 1));
    let swapped = kernel(
        "key:Address,threshold:u32,ledgers:u32",
        &format!("renews {{ {call} }}"),
        "e.storage().persistent().extend_ttl(&key,ledgers,threshold);",
    );
    assert_eq!(
        solver_for(keyed_obligation(&swapped, 77, 1)).check(),
        SatResult::Sat
    );
}

fn keyed_obligation(bytes: &[u8], tag: u32, domain: u64) -> Bool {
    let (args, valid) = inputs([tag, 4, 4]);
    let [key, threshold, ledgers] = args.clone();
    direct(
        bytes,
        "7",
        &args,
        &valid,
        &[key, word(domain), threshold, ledgers],
    )
}

#[test]
fn keyed_storage_preserves_domain_key_and_each_tagged_count() {
    for (key, tag) in [("u32", 4), ("Address", 77)] {
        for (domain, id) in [("temporary", 0), ("persistent", 1)] {
            unsat(
                &format!("TTL {domain} {key} threshold and target"),
                keyed_obligation(&keyed(domain, key), tag, id),
            );
        }

        let bytes = request(
            &format!("key:{key},ledgers:u32,min:u32,max:u32"),
            "modifies",
            "e.storage().persistent().extend_ttl_with_limits(&key,ledgers,min,max)",
        );
        let (args, valid) = inputs([tag, 4, 4, 4]);
        let [id, ledgers, min, max] = args.clone();
        unsat(
            &format!("TTL persistent {key} target and limits"),
            direct(
                &bytes,
                "f",
                &args,
                &valid,
                &[id, word(1), ledgers, min, max],
            ),
        );
    }
}

#[test]
fn deployer_selects_the_exact_contract_instance_or_code() {
    // The original API chooses between three imports. The limited API
    // has one import and places a raw scope after the target address.
    for (name, field, scope) in [
        ("extend_ttl", "9", 0),
        ("extend_ttl_for_contract_instance", "c", 1),
        ("extend_ttl_for_code", "d", 2),
    ] {
        let bytes = request(
            "target:Address,threshold:u32,ledgers:u32",
            "uses",
            &format!("e.deployer().{name}(target,threshold,ledgers)"),
        );
        let (args, valid) = inputs([77, 4, 4]);
        unsat(
            &format!("TTL deployer {name}"),
            direct(&bytes, field, &args, &valid, &args),
        );

        let bytes = request(
            "target:Address,ledgers:u32,min:u32,max:u32",
            "uses",
            &format!("e.deployer().{name}_with_limits(target,ledgers,min,max)"),
        );
        let (args, valid) = inputs([77, 4, 4, 4]);
        let [target, ledgers, min, max] = args.clone();
        unsat(
            &format!("TTL deployer {name}_with_limits"),
            direct(
                &bytes,
                "g",
                &args,
                &valid,
                &[target, word(scope), ledgers, min, max],
            ),
        );
    }
}

#[test]
fn current_instance_and_code_use_the_address_from_the_host_only_when_needed() {
    let bytes = request(
        "threshold:u32,ledgers:u32",
        "uses",
        "e.storage().instance().extend_ttl(threshold,ledgers)",
    );
    let (args, valid) = inputs([4, 4]);
    unsat(
        "TTL current instance and code",
        direct(&bytes, "8", &args, &valid, &args),
    );

    let bytes = request(
        "ledgers:u32,min:u32,max:u32",
        "uses",
        "e.storage().instance().extend_ttl_with_limits(ledgers,min,max)",
    );
    let (args, valid) = inputs([4, 4, 4]);
    let address = BV::new_const("current_address", 32).concat(u32v(77));
    let get = Bool::new_const("address_failed");
    let extend = Bool::new_const("extension_failed");
    let need = Bool::and(&[valid.clone(), get.not()]);
    let module = Module::with_imports(&bytes, &[("x", "7", 0), ("l", "g", 5)]);
    let (out, trace) = module.scripted(
        "run",
        &args,
        &[
            Reply {
                import: 0,
                word: address.clone(),
                trap: get.clone(),
            },
            ack(1, &extend),
        ],
    );
    let [ledgers, min, max] = args;
    unsat(
        "TTL current instance and code with limits",
        Bool::or(&[
            trace[0].enabled.xor(&valid),
            mismatch(&trace[1], &need, &[address, word(0), ledgers, min, max]),
            completion(out, Bool::or(&[valid.not(), get, extend])),
        ]),
    );
}

#[test]
fn failure_of_the_first_extension_prevents_the_second_request() {
    let bytes = kernel(
        "key:Address,first:u32,long:u32,second:u32,short:u32",
        "modifies { e.storage().persistent().extend_ttl(&key,first,long),
                    e.storage().temporary().extend_ttl(&key,second,short) }",
        "let storage=e.storage();
         storage.persistent().extend_ttl(&key,first,long);
         storage.temporary().extend_ttl(&key,second,short);",
    );
    let (args, valid) = inputs([77, 4, 4, 4, 4]);
    let first = Bool::new_const("persistent_failed");
    let second = Bool::new_const("temporary_failed");
    let need = Bool::and(&[valid.clone(), first.not()]);
    let module = Module::with_imports(&bytes, &[("l", "7", 4)]);
    let (out, trace) = module.scripted("run", &args, &[ack(0, &first), ack(0, &second)]);
    let [key, a, long, b, short] = args;
    unsat(
        "TTL ordered persistent and temporary extensions",
        Bool::or(&[
            mismatch(&trace[0], &valid, &[key.clone(), word(1), a, long]),
            mismatch(&trace[1], &need, &[key, word(0), b, short]),
            completion(out, Bool::or(&[valid.not(), first, second])),
        ]),
    );
}

#[test]
fn a_deadline_uses_checked_ledger_subtraction_and_an_inclusive_guard() {
    let bytes = kernel(
        "key:u32,threshold:u32,deadline:u32",
        "modifies { e.storage().persistent().extend_ttl(&key,threshold,deadline-e.ledger().sequence()) }",
        "let remaining=deadline-e.ledger().sequence();
         if threshold<=remaining { e.storage().persistent().extend_ttl(&key,threshold,remaining); }",
    );
    let (args, valid) = inputs([4, 4, 4]);
    let now = BV::new_const("ledger_sequence", 32);
    let read = Bool::new_const("ledger_failed");
    let extend = Bool::new_const("extension_failed");
    let module = Module::with_imports(&bytes, &[("x", "3", 0), ("l", "7", 4)]);
    let (out, trace) = module.scripted(
        "run",
        &args,
        &[
            Reply {
                import: 0,
                word: now.concat(u32v(4)),
                trap: read.clone(),
            },
            ack(1, &extend),
        ],
    );
    // A widened sum is independent of the emitted subtraction. Do not
    // wrap through zero when the caller's threshold is near u32::MAX.
    let [key, threshold, deadline] = args;
    let end = deadline.extract(63, 32);
    let enough = now
        .zero_ext(1)
        .bvadd(threshold.extract(63, 32).zero_ext(1))
        .bvule(end.zero_ext(1));
    let request = Bool::and(&[valid.clone(), read.not(), enough]);
    let remaining = end.bvsub(&now).concat(u32v(4));
    let trap = Bool::or(&[
        valid.not(),
        read,
        end.bvult(&now),
        Bool::and(&[request.clone(), extend]),
    ]);
    unsat(
        "TTL absolute ledger deadline and caller threshold",
        Bool::or(&[
            trace[0].enabled.xor(&valid),
            mismatch(&trace[1], &request, &[key, word(1), threshold, remaining]),
            completion(out, trap),
        ]),
    );
}

#[test]
fn swapping_only_the_two_emitted_ledger_operands_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = keyed("persistent", "Address");
    let mut sites = Vec::new();
    for payload in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = payload.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for window in ops.windows(3) {
            if let [(Operator::LocalGet { local_index: x }, a), (Operator::LocalGet { local_index: y }, b), (Operator::Call { function_index: 0 }, _)] =
                window
            {
                assert_ne!(x, y);
                assert!(*x < 128 && *y < 128);
                sites.push((a + 1, b + 1));
            }
        }
    }
    assert_eq!(sites.len(), 1);
    bytes.swap(sites[0].0, sites[0].1);
    // Ask for an ordinary request with a positive threshold below the
    // requested lifetime, and isolate argument order from host failure.
    let ([_, threshold, ledgers], valid) = inputs([77, 4, 4]);
    let solver = solver_for(keyed_obligation(&bytes, 77, 1));
    solver.assert(Bool::new_const("extension_failed").not());
    solver.assert(threshold.extract(63, 32).bvugt(u32v(0)));
    solver.assert(threshold.extract(63, 32).bvult(ledgers.extract(63, 32)));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    assert!(model.eval(&valid, true).unwrap().as_bool().unwrap());
    assert!(model
        .eval(&threshold.ne(&ledgers), true)
        .unwrap()
        .as_bool()
        .unwrap());
}
