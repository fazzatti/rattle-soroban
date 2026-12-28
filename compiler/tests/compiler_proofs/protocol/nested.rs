//! Keep the amount authorized for the target distinct from the amount
//! relayed through the bridge. Comparing them is the host's responsibility.
use super::*;

const SOURCE: &str = include_str!("../../parity/nested/contract.rt");

fn symbol(text: &str) -> BV {
    word(
        soroban_env_common::Symbol::try_from_small_str(text)
            .unwrap()
            .to_val()
            .get_payload(),
    )
}

fn run(bytes: &[u8]) -> Claim {
    let module = Module::with_imports(
        bytes,
        &[
            ("x", "7", 0), // get_current_contract_address
            ("m", "9", 3), // map_new_from_linear_memory
            ("a", "3", 1), // authorize_as_curr_contract
            ("d", "_", 3), // call
            ("v", "g", 2), // vec_new_from_linear_memory
        ],
    );
    let args = ["bridge", "target", "allowed", "actual"].map(raw);
    let [bridge, target, allowed, actual] = &args;
    let mut t = Trace::new();
    t.require(Bool::and(&[
        tag(bridge, 77),
        tag(target, 77),
        tag(allowed, 4),
        tag(actual, 4),
    ]));

    let owner = t.object(0, &[], 77);
    let authorized = t.vector(4, &[owner.clone(), allowed.clone()]);
    let context = t.record(
        1,
        &[
            ("args", authorized),
            ("contract", target.clone()),
            ("fn_name", symbol("store")),
        ],
    );
    let children = t.empty(4, 75);
    let invocation = t.record(1, &[("context", context), ("sub_invocations", children)]);
    let entry = t.vector(4, &[symbol("Contract"), invocation]);
    let permissions = t.vector(4, &[entry]);
    t.call(2, &[permissions], word(2));

    let payload = t.vector(4, &[owner, actual.clone()]);
    let relay = t.vector(4, &[target.clone(), symbol("store"), payload]);
    let reply = t.call(
        3,
        &[bridge.clone(), symbol("relay"), relay],
        raw("bridge_reply"),
    );
    t.require(reply.eq(word(2)));
    t.finish(&module, "run", &args, word(2))
}

#[test]
fn each_authorized_field_and_relay_operand_reaches_the_right_call() {
    run(&artifact(SOURCE))
        .prove("nested.run approval tree, relay, void reply and all host failures");
}

#[test]
fn substituting_the_requested_amount_for_consent_changes_the_approval() {
    let original = artifact(SOURCE);
    let mut mutant = original.clone();
    let at = last_read(&original, "run", 2);
    mutant[at] = 3;
    let witness = run(&mutant).witness();
    assert_ne!(witness.inputs[2], witness.inputs[3]);
    let amount = |bytes: &[u8]| {
        let first = witness.replay(bytes, "run", 1);
        assert_eq!(first.args[1], (2 << 32) | 4);
        let start = (first.args[0] >> 32) as usize + 8;
        u64::from_le_bytes(first.memory[start..start + 8].try_into().unwrap())
    };
    assert_eq!(amount(&original), witness.inputs[2]);
    assert_eq!(amount(&mutant), witness.inputs[3]);
}

#[test]
fn a_misspelled_authorization_field_changes_the_constructor_bytes() {
    let original = artifact(SOURCE);
    let key = b"sub_invocations";
    let mut offsets = Vec::new();
    for payload in Parser::new(0).parse_all(&original) {
        if let Payload::DataSection(data) = payload.unwrap() {
            for segment in data {
                let segment = segment.unwrap();
                let start = segment.range.end - segment.data.len();
                for (i, bytes) in segment.data.windows(key.len()).enumerate() {
                    if bytes == key {
                        offsets.push(start + i);
                    }
                }
            }
        }
    }
    assert_eq!(offsets.len(), 1);
    let mut mutant = original.clone();
    mutant[offsets[0]] = b'x';
    let witness = run(&mutant).witness();
    let field = |bytes: &[u8]| {
        let record = witness.replay(bytes, "run", 4);
        let ptr = (record.args[0] >> 32) as usize + 8;
        let slice = &record.memory[ptr..ptr + 8];
        let start = u32::from_le_bytes(slice[..4].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(slice[4..].try_into().unwrap()) as usize;
        record.memory[start..start + length].to_vec()
    };
    assert_eq!(field(&original), key);
    assert_eq!(field(&mutant), b"xub_invocations");
}
