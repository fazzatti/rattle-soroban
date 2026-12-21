//! Exercise Rattle implementations of the callbacks and events that
//! a contract client cannot invoke. The original XDR supplies all expected
//! values. These probes test the ABI, not the reference's business rules.
use super::super::{directory, environment};
use super::*;
use soroban_sdk::{
    auth::{Context, ContractContext},
    xdr::{ScSpecEventDataFormat as Format, ScSpecEventParamLocationV0 as Location, ScSpecEventV0},
    BytesN, IntoVal,
};

fn modules() -> impl Iterator<Item = (String, Vec<Entry>)> {
    let mut files = fs::read_dir(directory("RATTLE_CLIENT_FIXTURES"))
        .unwrap()
        .map(|p| p.unwrap().path())
        .collect::<Vec<_>>();
    files.sort();
    files.into_iter().map(|path| {
        let original = fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        (name, soroban_spec::read::from_wasm(&original).unwrap())
    })
}

fn callback<'a>(spec: &'a [Entry], name: &str) -> Option<&'a ScSpecFunctionV0> {
    spec.iter().find_map(|entry| match entry {
        Entry::FunctionV0(f) if f.name.0.as_slice() == name.as_bytes() => Some(f),
        _ => None,
    })
}

fn register(e: &Env, name: &str, spec: &[Entry]) -> (Address, Vec<ScVal>) {
    let wasm = fs::read(directory("RATTLE_BINDING_DIR").join(name)).unwrap();
    let mut inputs = Inputs { spec, seed: 0 };
    let mut params = Vec::new();
    if let Some(ctor) = callback(spec, "__constructor") {
        for arg in ctor.inputs.iter() {
            params.push(inputs.sample(&arg.type_));
        }
    }
    let args =
        soroban_sdk::Vec::from_iter(e, params.iter().map(|p| Val::try_from_val(e, p).unwrap()));
    (e.register(wasm.as_slice(), args), params)
}

#[test]
fn all_reference_constructors_preserve_each_value_and_its_position() {
    let mut count = 0;
    for (name, spec) in modules() {
        if callback(&spec, "__constructor").is_none() {
            continue;
        }
        let e = environment();
        let (id, params) = register(&e, &name, &spec);
        let result =
            e.invoke_contract::<Val>(&id, &Symbol::new(&e, "captured"), soroban_sdk::vec![&e]);
        assert_eq!(
            ScVal::try_from_val(&e, &result).unwrap(),
            vector(params),
            "{name}"
        );
        count += 1;
    }
    assert_eq!(count, 50);
}

#[test]
fn the_host_dispatches_all_account_callbacks_with_a_single_use_approval() {
    let mut count = 0;
    for (name, spec) in modules() {
        let Some(check) = callback(&spec, "__check_auth") else {
            continue;
        };
        let e = environment();
        let (id, _) = register(&e, &name, &spec);
        let mut inputs = Inputs {
            spec: &spec,
            seed: 0,
        };
        let payload = BytesN::<32>::from_array(&e, &[1; 32]);
        let witness_type = &check.inputs[1].type_;
        let witness = Val::try_from_val(&e, &inputs.sample(witness_type)).unwrap();
        let other = Val::try_from_val(&e, &inputs.sample(witness_type)).unwrap();
        let context = soroban_sdk::vec![
            &e,
            Context::Contract(ContractContext {
                contract: id.clone(),
                fn_name: Symbol::new(&e, "send"),
                args: soroban_sdk::vec![&e, 42u32.into_val(&e)],
            })
        ];
        let call = |hash: &BytesN<32>, data: Val, c: &soroban_sdk::Vec<Context>| {
            e.try_invoke_contract_check_auth::<Error>(&id, hash, data, c)
        };
        assert_eq!(
            call(&payload, witness, &context),
            Err(Ok(Error::from_contract_error(1))),
            "{name}"
        );
        e.as_contract(&id, || {
            e.storage().temporary().set(
                &Symbol::new(&e, "Approval"),
                &(payload.clone(), witness, context.clone()),
            );
        });
        let mismatch = Err(Ok(Error::from_contract_error(2)));
        assert_eq!(
            call(&BytesN::from_array(&e, &[2; 32]), witness, &context),
            mismatch,
            "different payload for {name}"
        );
        assert_eq!(
            call(&payload, other, &context),
            mismatch,
            "different witness for {name}"
        );
        assert_eq!(
            call(&payload, witness, &soroban_sdk::vec![&e]),
            mismatch,
            "different context for {name}"
        );
        assert_eq!(call(&payload, witness, &context), Ok(()), "{name}");
        assert_eq!(
            call(&payload, witness, &context),
            Err(Ok(Error::from_contract_error(1))),
            "replay for {name}"
        );
        count += 1;
    }
    assert_eq!(count, 3);
}

fn expected(event: &ScSpecEventV0, values: &[ScVal]) -> (Vec<ScVal>, ScVal) {
    let mut topics: Vec<_> = event
        .prefix_topics
        .iter()
        .cloned()
        .map(ScVal::Symbol)
        .collect();
    let mut data = vec![];
    for (param, value) in event.params.iter().zip(values) {
        match param.location {
            Location::TopicList => topics.push(value.clone()),
            Location::Data => data.push(ScMapEntry {
                key: symbol(param.name.as_slice()),
                val: value.clone(),
            }),
        }
    }
    let body = match event.data_format {
        Format::SingleValue => {
            assert_eq!(data.len(), 1);
            data.pop().unwrap().val
        }
        Format::Map => {
            data.sort_by(|a, b| a.key.cmp(&b.key));
            ScVal::Map(Some(data.try_into().unwrap()))
        }
        Format::Vec => vector(data.into_iter().map(|f| f.val).collect()),
    };
    (topics, body)
}

#[test]
fn rattle_publishes_the_exact_topics_and_payload_of_every_reference_event() {
    let mut count = 0;
    for (name, spec) in modules() {
        let mut events = spec
            .iter()
            .filter_map(|entry| match entry {
                Entry::EventV0(e) => Some(e),
                _ => None,
            })
            .peekable();
        if events.peek().is_none() {
            continue;
        }
        let e = environment();
        let (publisher, _) = register(&e, &name, &spec);
        let ScAddress::Contract(id) = ScAddress::from(&publisher) else {
            panic!()
        };
        for (i, event) in events.enumerate() {
            let label = format!("{name:?} event {:?}", event.name);
            let mut inputs = Inputs {
                spec: &spec,
                seed: 0,
            };
            let params = event
                .params
                .iter()
                .map(|p| inputs.sample(&p.type_))
                .collect::<Vec<_>>();
            let args = soroban_sdk::Vec::from_iter(
                &e,
                params.iter().map(|p| Val::try_from_val(&e, p).unwrap()),
            );
            let selector = Symbol::new(&e, &format!("publish_{i}"));
            let result = e.try_invoke_contract::<(), Error>(&publisher, &selector, args);
            assert!(matches!(result, Ok(Ok(()))), "{label}: {result:?}");
            let receipts = e
                .host()
                .get_events()
                .unwrap()
                .0
                .into_iter()
                .filter(|t| !t.failed_call && t.event.type_ == ContractEventType::Contract)
                .collect::<Vec<_>>();
            assert_eq!(receipts.len(), 1, "{label}");
            assert_eq!(receipts[0].event.contract_id.as_ref(), Some(&id), "{label}");
            let ContractEventBody::V0(body) = &receipts[0].event.body;
            let (topics, data) = expected(event, &params);
            assert_eq!(body.topics.as_slice(), topics.as_slice(), "{label}");
            assert_eq!(body.data, data, "{label}");
            count += 1;
        }
    }
    assert_eq!(count, 433, "review the pinned OpenZeppelin event surface");
}
