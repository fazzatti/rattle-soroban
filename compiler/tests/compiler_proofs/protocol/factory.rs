//! Lifecycle calls for all fourteen exports of the factory fixture. Deployment,
//! tag resolution, persistence, and replacement are opaque host operations.
use super::*;

const SOURCE: &str = include_str!("../../parity/factory/contract.rt");

fn factory(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("l", "5", 1), // upload_wasm
            ("b", "8", 1), // bytes_len
            ("x", "7", 0), // get_current_contract_address
            ("l", "a", 2), // get_contract_id
            ("l", "e", 4), // create_contract_with_constructor
            ("l", "b", 1), // get_asset_contract_id
            ("l", "4", 1), // create_asset_contract
            ("l", "h", 1), // create_executable_tag
            ("l", "_", 3), // put_contract_data
            ("l", "7", 4), // extend_contract_data_ttl
            ("l", "0", 2), // has_contract_data
            ("l", "1", 2), // get_contract_data
            ("x", "3", 0), // get_ledger_sequence
            ("l", "f", 5), // extend_contract_data_ttl_v2
            ("l", "i", 5), // create_external_ref_contract
            ("l", "6", 1), // update_current_contract_wasm
            ("v", "3", 1), // vec_len
            ("v", "1", 2), // vec_get
            ("b", "m", 3), // symbol_index_in_linear_memory
            ("v", "0", 3), // vec_put
            ("x", "0", 2), // obj_cmp
            ("m", "c", 4), // map_unpack_to_linear_memory
            ("m", "9", 3), // map_new_from_linear_memory
            ("m", "1", 2), // map_get
            ("l", "j", 2), // update_current_contract_executable_ref
            ("v", "g", 2), // vec_new_from_linear_memory
        ],
    )
}

// Validate each BytesN independently and at the point of use. In
// particular, a well-tagged salt can incur a length request before the
// second input is even inspected. Allow arbitrary host length words.
fn bytes32(t: &mut Trace, guard: &Bool, value: &BV) {
    t.require(guard.implies(tag(value, 72)));
    let length = raw(&format!("length_{}", t.replies.len()));
    t.request(
        guard,
        1,
        Arguments::Words(vec![value.clone()]),
        length.clone(),
    );
    t.require(guard.implies(length.eq(number(32))));
}

fn check(t: &mut Trace, bytes: &BV) {
    bytes32(t, &Bool::from_bool(true), bytes);
}

fn create(m: &Module<'_>) -> Claim {
    let args = ["salt", "hash"].map(raw);
    let [salt, hash] = &args;
    let mut t = Trace::new();
    check(&mut t, salt);
    check(&mut t, hash);
    let deployer = t.object(2, &[], 77);
    let parameters = t.empty(25, 75);
    let result = t.object(4, &[deployer, hash.clone(), salt.clone(), parameters], 77);
    t.finish(m, "create", &args, result)
}

#[test]
fn code_upload_create_and_upgrade_keep_exact_hashes_and_lengths() {
    let bytes = artifact(SOURCE);
    let m = factory(&bytes);
    let mut t = Trace::new();
    let wasm = raw("wasm");
    t.require(tag(&wasm, 72));
    let uploaded = t.call(0, std::slice::from_ref(&wasm), raw("uploaded"));
    check(&mut t, &uploaded);
    t.finish(&m, "publish", &[wasm], uploaded)
        .prove("factory.publish");

    create(&m).prove("factory.create");

    let mut t = Trace::new();
    let hash = raw("hash");
    check(&mut t, &hash);
    t.call(15, std::slice::from_ref(&hash), word(2));
    t.finish(&m, "replace", &[hash], word(2))
        .prove("factory.replace");
}

#[test]
fn prediction_and_asset_deployment_use_their_own_addresses_and_pair_order() {
    let bytes = artifact(SOURCE);
    let m = factory(&bytes);
    let mut t = Trace::new();
    let salt = raw("salt");
    check(&mut t, &salt);
    // The two requests need not yield identical numeric handles.
    let explicit = t.object(2, &[], 77);
    let implicit = t.object(2, &[], 77);
    let a = t.object(3, &[implicit, salt.clone()], 77);
    let b = t.object(3, &[explicit, salt.clone()], 77);
    let pair = t.vector(25, &[a, b]);
    t.finish(&m, "predict", &[salt], pair)
        .prove("factory.predict");

    let mut t = Trace::new();
    let asset = raw("asset");
    t.require(tag(&asset, 72));
    let predicted = t.object(5, std::slice::from_ref(&asset), 77);
    let created = t.object(6, std::slice::from_ref(&asset), 77);
    let pair = t.vector(25, &[predicted, created]);
    t.finish(&m, "asset", &[asset], pair).prove("factory.asset");
}

fn key(t: &mut Trace, name: &BV) -> BV {
    t.object(7, std::slice::from_ref(name), 79)
}

#[test]
fn only_successful_persistent_writes_advance_to_the_first_extension() {
    let bytes = artifact(SOURCE);
    let m = factory(&bytes);
    let mut t = Trace::new();
    let name = raw("name");
    let hash = raw("hash");
    t.require(tag(&name, 73));
    check(&mut t, &hash);
    let first = key(&mut t, &name);
    t.call(8, &[first, hash.clone(), word(1)], word(2));
    let next = key(&mut t, &name);
    t.call(9, &[next, word(1), number(15_000), number(20_000)], word(2));
    t.finish(&m, "set", &[name.clone(), hash], word(2))
        .prove("factory.set");

    let mut t = Trace::new();
    t.require(tag(&name, 73));
    let reference = key(&mut t, &name);
    t.call(
        13,
        &[
            reference,
            word(1),
            number(50_000),
            number(100),
            number(15_000),
        ],
        word(2),
    );
    t.finish(&m, "renew", &[name], word(2))
        .prove("factory.renew");
}

#[test]
fn information_keeps_the_presence_flag_and_validates_only_a_present_hash() {
    let bytes = artifact(SOURCE);
    let mut t = Trace::new();
    let name = raw("name");
    t.require(tag(&name, 73));
    // Keep the two has() replies independent. No consistency or handle
    // sharing between requests is needed to prove the guest's behavior.
    let has = flag(Bool::new_const("first_has"), 64);
    let first = key(&mut t, &name);
    t.call(10, &[first, word(1)], has.clone());
    let found = Bool::new_const("second_has");
    let second = key(&mut t, &name);
    t.call(10, &[second.clone(), word(1)], flag(found.clone(), 64));
    let hash = t.request(
        &found,
        11,
        Arguments::Words(vec![second, word(1)]),
        raw("stored"),
    );
    bytes32(&mut t, &found, &hash);
    let ledger = t.call(12, &[], BV::new_const("ledger", 32).concat(u32v(4)));
    let result = t.vector(25, &[has, found.ite(&hash, &word(2)), ledger]);
    let info = t.finish(&factory(&bytes), "info", &[name], result);
    for path in [found.clone(), found.not()] {
        assert_eq!(
            solver_for(Bool::and(&[info.success.clone(), path])).check(),
            SatResult::Sat
        );
    }
    info.prove("factory.info");
}

fn subscribe(bytes: &[u8], separate_owner: bool, tuple: bool) -> Claim {
    let mut t = Trace::new();
    let external = raw("external");
    let name = raw("name");
    let salt = raw("salt");
    let mut inputs = vec![];
    if separate_owner {
        t.require(tag(&external, 77));
        inputs.push(external.clone());
    }
    inputs.extend([name.clone(), salt.clone()]);
    t.require(tag(&name, 73));
    check(&mut t, &salt);
    let deployer = t.object(2, &[], 77);
    let owner = if separate_owner {
        external
    } else {
        deployer.clone()
    };
    // SDK 30.1 deploy.rs evaluates each field before entering deploy_contract.
    // Its external branch creates the tag before calling constructor_args.into_val.
    let ledger = tuple.then(|| t.call(12, &[], BV::new_const("height", 32).concat(u32v(4))));
    let reference = key(&mut t, &name);
    let ctor = match ledger {
        None => t.empty(25, 75),
        Some(height) => t.vector(25, &[height, number(7)]),
    };
    let output = t.object(14, &[deployer, owner, reference, salt, ctor], 77);
    t.finish(&factory(bytes), "subscribe", &inputs, output)
}

#[test]
fn an_external_reference_can_have_a_different_owner_from_the_deployer() {
    subscribe(&artifact(SOURCE), false, false).prove("factory.subscribe");
    // In the Rattle fixture the two addresses are deliberately identical.
    // Keep them independent here so interchanging them would be visible.
    let separate = SOURCE
        .replace(
            "subscribe(e: Env, tag:",
            "subscribe(e: Env, external: Address, tag:",
        )
        .replace(
            "ContractExecutableRef { owner, tag }",
            "ContractExecutableRef { owner:external, tag }",
        );
    subscribe(&artifact(&separate), true, false)
        .prove("factory.subscribe with separate executable owner");
}

#[test]
fn external_constructor_evaluates_the_fields_before_the_tag_and_packs_after_it() {
    let fields = SOURCE.replace(
        "ContractExecutableRef { owner, tag }), ())",
        "ContractExecutableRef { owner, tag }), (e.ledger().sequence(),7u32))",
    );
    subscribe(&artifact(&fields), false, true)
        .prove("factory.subscribe with evaluated constructor fields");
}

#[test]
fn swapping_the_validated_hash_and_salt_changes_the_deployment() {
    let original = artifact(SOURCE);
    let mut mutant = original.clone();
    let hash = last_read(&original, "create", 1);
    // The immutable salt now stays in its checked parameter slot.
    // Only redirect the final reads, after both BytesN validations.
    let salt = last_read(&original, "create", 0);
    mutant.swap(hash, salt);
    let witness = create(&factory(&mutant)).witness();
    let [salt, hash] = witness.inputs[..] else {
        panic!()
    };
    assert_ne!(salt, hash);
    let before = witness.replay(&original, "create", 4);
    let after = witness.replay(&mutant, "create", 4);
    assert_eq!(before.args[1..3], [hash, salt]);
    assert_eq!(after.args[1..3], [salt, hash]);
    assert_eq!(before.args[0], after.args[0]);
    assert_eq!(before.args[3], after.args[3]);
}

fn small(name: &str) -> BV {
    word(
        soroban_env_common::Symbol::try_from_small_bytes(name.as_bytes())
            .unwrap()
            .as_val()
            .get_payload(),
    )
}

fn bootstrap(m: &Module<'_>) -> Claim {
    let inputs = ["salt", "hash", "admin"].map(raw);
    let [salt, hash, admin] = &inputs;
    let mut t = Trace::new();
    check(&mut t, salt);
    check(&mut t, hash);
    t.require(tag(admin, 77));
    let args = t.vector(25, std::slice::from_ref(admin));
    let deployer = t.object(2, &[], 77);
    let child = t.object(4, &[deployer, hash.clone(), salt.clone(), args], 77);
    t.finish(m, "bootstrap", &inputs, child)
}

// Loading an object from a map can reissue a different numeric handle.
// Require type checks on the actual reads, using both as raw words.
fn fields(t: &mut Trace, guard: &Bool, map: &BV) -> [BV; 2] {
    [("owner", 77), ("tag", 73)].map(|(name, kind)| {
        let value = t.request(
            guard,
            23,
            Arguments::Words(vec![map.clone(), small(name)]),
            raw(name),
        );
        t.require(guard.implies(tag(&value, kind)));
        value
    })
}

fn bind(m: &Module<'_>) -> Claim {
    let inputs = ["salt", "name"].map(raw);
    let [salt, name] = &inputs;
    let mut t = Trace::new();
    check(&mut t, salt);
    t.require(tag(name, 73));
    let owner = t.object(2, &[], 77);
    let record = t.record(22, &[("owner", owner.clone()), ("tag", name.clone())]);
    let deployer = t.object(2, &[], 77);
    // The just-constructed immutable map is still in the first row.
    // Script both static map_get sites, requiring each to be unreachable.
    // Deployment must use the exact words passed to the bulk constructor.
    let _ = fields(&mut t, &Bool::from_bool(false), &record);
    let reference = key(&mut t, name);
    let args = t.empty(25, 75);
    let child = t.object(14, &[deployer, owner, reference, salt.clone(), args], 77);
    t.finish(m, "bind", &inputs, child)
}

#[test]
fn constructor_and_bound_reference_use_exact_argument_words_and_record_keys() {
    let bytes = artifact(SOURCE);
    let m = factory(&bytes);
    bootstrap(&m).prove("factory.bootstrap");
    bind(&m).prove("factory.bind");
}

#[test]
fn reading_the_cached_tag_in_place_of_the_bound_owner_has_a_counterexample() {
    let mut bytes = artifact(SOURCE);
    let mut owner = None;
    for section in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        for op in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            if let (Operator::I64Load { memarg }, at) = op.unwrap() {
                if memarg.offset == 96 {
                    assert_eq!(&bytes[at + 1..at + 3], &[3, 96]);
                    assert!(owner.replace(at + 2).is_none());
                }
            }
        }
    }
    // The next word in this row holds the String supplied as the tag.
    bytes[owner.unwrap()] = 104;
    let claim = bind(&factory(&bytes));
    let solver = solver_for(claim.wrong);
    solver.assert(claim.success);
    assert_eq!(solver.check(), SatResult::Sat);
}

fn handle(t: &Trace, kind: u32) -> BV {
    BV::new_const(format!("handle_{}", t.replies.len()), 32).concat(u32v(kind))
}

fn item(t: &mut Trace, guard: &Bool, code: &BV) -> BV {
    let value = raw(&format!("payload_{}", t.replies.len()));
    t.request(
        guard,
        17,
        Arguments::Words(vec![code.clone(), number(1)]),
        value,
    )
}

// Validate the host's two raw field words, then compare both names and
// both re-encoded words at map_new. Each unpack gets independent contents.
fn reference(t: &mut Trace, m: &mut Module<'_>, guard: &Bool, code: &BV) -> BV {
    let map = item(t, guard, code);
    t.require(guard.implies(tag(&map, 76)));
    let fields = ["owner", "tag"].map(|name| raw(&format!("{name}_{}", t.replies.len())));
    m.map_pair(t.replies.len(), fields.clone());
    t.request(guard, 21, Arguments::Lookup(map, ["owner", "tag"]), word(2));
    let [owner, name] = fields;
    t.require(guard.implies(Bool::and(&[tag(&owner, 77), tag(&name, 73)])));
    t.request(
        guard,
        22,
        Arguments::Record(vec![("owner", owner), ("tag", name)]),
        handle(t, 76),
    )
}

// Check the public ContractExecutable adapter, including rejected lengths,
// unknown discriminants, invalid field tags and failed host calls. No ABI
// preconditions are imposed on the code argument itself.
fn executable(t: &mut Trace, m: &mut Module<'_>, code: &BV) -> (BV, Bool) {
    let yes = Bool::from_bool(true);
    t.require(tag(code, 75));
    let n = t.call(
        16,
        std::slice::from_ref(code),
        BV::new_const("length", 32).concat(u32v(4)),
    );
    t.require(n.ne(number(0)));
    let name = t.call(17, &[code.clone(), number(0)], raw("variant_name"));
    t.require(Bool::or(&[
        name.bvand(word(255)).eq(word(14)),
        tag(&name, 74),
    ]));
    let index = t.request(
        &yes,
        18,
        Arguments::Lookup(name, ["ExternalRef", "Wasm"]),
        raw("variant"),
    );
    let external = index.eq(number(0));
    let wasm = index.eq(number(1));
    t.require(Bool::or(&[external.clone(), wasm.clone()]));
    t.require(n.eq(number(2)));
    let checked = reference(t, m, &external, code);
    let updated = t.request(
        &external,
        19,
        Arguments::Words(vec![code.clone(), number(1), checked]),
        handle(t, 75),
    );
    let hash = item(t, &wasm, code);
    bytes32(t, &wasm, &hash);
    (external.ite(&updated, code), wasm)
}

// Assume the immutable vector preserves its variant on reread. Wasm may
// be a small Symbol or an equivalent host object. ExternalRef cannot fit
// inline. Object comparison is the host's exact answer for these two
// alternatives. All payload reads, handles and failures remain independent.
fn dispatch(
    t: &mut Trace,
    m: &mut Module<'_>,
    code: &BV,
    wasm: &Bool,
    inline: &Bool,
    deploy: Option<[BV; 3]>,
) -> BV {
    let name = small("Wasm");
    let immediate = Bool::and(&[wasm.clone(), inline.clone()]);
    let symbol = immediate.ite(&name, &handle(t, 74));
    t.call(17, &[code.clone(), number(0)], symbol.clone());
    t.request(
        &immediate.not(),
        20,
        Arguments::Words(vec![symbol, name]),
        wasm.ite(&word(0), &word(u64::MAX)),
    );

    let hash = item(t, wasm, code);
    bytes32(t, wasm, &hash);
    let direct = if let Some([sender, salt, args]) = &deploy {
        t.request(
            wasm,
            4,
            Arguments::Words(vec![sender.clone(), hash, salt.clone(), args.clone()]),
            handle(t, 77),
        )
    } else {
        t.request(wasm, 15, Arguments::Words(vec![hash]), word(2))
    };

    let external = wasm.not();
    let record = reference(t, m, &external, code);
    let [owner, tag] = fields(t, &external, &record);
    let key = t.request(&external, 7, Arguments::Words(vec![tag]), handle(t, 79));
    if let Some([sender, salt, args]) = deploy {
        let indirect = t.request(
            &external,
            14,
            Arguments::Words(vec![sender, owner, key, salt, args]),
            handle(t, 77),
        );
        wasm.ite(&direct, &indirect)
    } else {
        t.request(&external, 24, Arguments::Words(vec![owner, key]), word(2));
        word(2)
    }
}

#[test]
fn a_locally_constructed_wasm_executable_forwards_the_constructor_vector() {
    let bytes = artifact(SOURCE);
    let mut m = factory(&bytes);
    let inputs = ["salt", "hash", "args"].map(raw);
    let [salt, hash, args] = &inputs;
    let mut t = Trace::new();
    check(&mut t, salt);
    check(&mut t, hash);
    t.require(tag(args, 75));
    let code = t.vector(25, &[small("Wasm"), hash.clone()]);
    let deployer = t.object(2, &[], 77);
    let yes = Bool::from_bool(true);
    let child = dispatch(
        &mut t,
        &mut m,
        &code,
        &yes,
        &yes,
        Some([deployer, salt.clone(), args.clone()]),
    );
    t.finish(&m, "create_many", &inputs, child)
        .prove("factory.create_many");
}

fn dynamic(bytes: &[u8], install: bool) -> (Claim, Bool, Bool) {
    let mut m = factory(bytes);
    let mut t = Trace::new();
    let mut inputs = Vec::new();
    let salt = raw("salt");
    if install {
        check(&mut t, &salt);
        inputs.push(salt.clone());
    }
    let code = raw("code");
    inputs.push(code.clone());
    let (code, wasm) = executable(&mut t, &mut m, &code);
    let deploy = install.then(|| {
        let admin = raw("admin");
        t.require(tag(&admin, 77));
        let args = t.vector(25, std::slice::from_ref(&admin));
        inputs.push(admin);
        [t.object(2, &[], 77), salt, args]
    });
    let inline = Bool::new_const("inline");
    let out = dispatch(&mut t, &mut m, &code, &wasm, &inline, deploy);
    let method = if install { "install" } else { "upgrade" };
    (t.finish(&m, method, &inputs, out), wasm, inline)
}

#[test]
fn both_dynamic_executable_paths_check_payloads_before_install_or_upgrade() {
    let bytes = artifact(SOURCE);
    for (install, name) in [(true, "factory.install"), (false, "factory.upgrade")] {
        let (claim, wasm, inline) = dynamic(&bytes, install);
        for path in [
            wasm.not(),
            Bool::and(&[wasm.clone(), inline.clone()]),
            Bool::and(&[wasm, inline.not()]),
        ] {
            assert_eq!(
                solver_for(Bool::and(&[claim.success.clone(), path])).check(),
                SatResult::Sat
            );
        }
        claim.prove(name);
    }
}

#[test]
fn passing_the_admin_in_place_of_the_constructor_vector_changes_the_request() {
    let original = artifact(SOURCE);
    let mut mutant = original.clone();
    mutant[last_read(&original, "bootstrap", 3)] = 2;
    let witness = bootstrap(&factory(&mutant)).witness();
    let before = witness.replay(&original, "bootstrap", 4);
    let after = witness.replay(&mutant, "bootstrap", 4);
    assert_eq!(before.args[..3], after.args[..3]);
    assert_eq!(before.args[3], witness.replies[2].1);
    assert_eq!(before.args[3] as u32, 75);
    assert_eq!(after.args[3], witness.inputs[2]);
    assert_eq!(after.args[3] as u32, 77);
}

#[test]
fn a_wrong_unpacked_slot_or_lost_branch_assignment_breaks_only_external_upgrade() {
    let bytes = artifact(SOURCE);
    let mut load = None;
    let mut assignment = None;
    for section in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = section.unwrap() else {
            continue;
        };
        let mut after_unpack = false;
        let mut after_put = false;
        for op in body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
        {
            let (op, at) = op.unwrap();
            match op {
                Operator::Call { function_index: 21 } => after_unpack = true,
                Operator::I64Load { memarg } if after_unpack => {
                    assert_eq!(memarg.offset, 0);
                    assert_eq!(&bytes[at + 1..at + 3], &[3, 0]);
                    load = Some(at + 2);
                    after_unpack = false;
                }
                Operator::Call { function_index: 19 } => after_put = true,
                Operator::LocalSet { local_index: 0 } if after_put => {
                    assert_eq!(bytes[at + 1], 0);
                    assert!(assignment.replace(at + 1).is_none());
                    after_put = false;
                }
                _ => {}
            }
        }
    }
    // Read tag in place of owner. Separately, assign the updated vector
    // to a scratch local rather than to the code that leaves the block.
    for (at, replacement) in [(load.unwrap(), 8), (assignment.unwrap(), 3)] {
        let mut mutant = bytes.clone();
        mutant[at] = replacement;
        let (claim, wasm, _) = dynamic(&mutant, false);
        let solver = solver_for(claim.wrong.clone());
        solver.assert(claim.success);
        solver.assert(wasm.not());
        solver.assert(tag(&raw("variant_name"), 74));
        assert_eq!(solver.check(), SatResult::Sat);
        unsat("unchanged Wasm upgrade", Bool::and(&[claim.wrong, wasm]));
    }
}
