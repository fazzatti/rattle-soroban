//! Compare one typed invocation of every callable method from the same SDK
//! ledger snapshot. A business-rule rejection counts as an ABI test only
//! after observing the exact selector and argument values enter the target.
//! The separate positive tests require a real success for every module.
mod bindings;

use super::reference;
use soroban_sdk::{
    testutils::{EnvTestConfig, Snapshot},
    xdr::{
        AccountId, ContractEventBody, ContractEventType, ContractId, Int128Parts,
        MuxedEd25519Account, PublicKey, ScAddress, ScMapEntry, ScSpecEntry as Entry,
        ScSpecFunctionV0, ScSpecTypeDef as Type, ScSpecUdtUnionCaseV0 as Case, ScVal, UInt128Parts,
        Uint256,
    },
    Address, Env, Error, Symbol, TryFromVal, Val,
};
use std::{
    collections::BTreeSet,
    env, fs,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

struct Inputs<'a> {
    spec: &'a [Entry],
    seed: u8,
}

fn vector(values: Vec<ScVal>) -> ScVal {
    ScVal::Vec(Some(values.try_into().unwrap()))
}

fn symbol(bytes: &[u8]) -> ScVal {
    ScVal::Symbol(soroban_sdk::xdr::ScSymbol(bytes.try_into().unwrap()))
}

impl Inputs<'_> {
    // Vary arguments of the same type to catch swaps. Use nonempty containers
    // and real union tags so nested encodings are exercised too.
    fn sample(&mut self, ty: &Type) -> ScVal {
        self.seed = self.seed.checked_add(1).unwrap();
        let n = self.seed;
        match ty {
            Type::U32 | Type::Val => ScVal::U32(n.into()),
            Type::Bool => ScVal::Bool(true),
            Type::U64 => ScVal::U64(n.into()),
            Type::U128 => ScVal::U128(UInt128Parts {
                hi: 1,
                lo: n.into(),
            }),
            Type::I128 => ScVal::I128(Int128Parts {
                hi: 0,
                lo: n.into(),
            }),
            Type::String => ScVal::String(soroban_sdk::xdr::ScString(
                format!("value{n}").as_str().try_into().unwrap(),
            )),
            Type::Symbol => symbol(format!("role{n}").as_bytes()),
            Type::Bytes => ScVal::Bytes(vec![n; 8].try_into().unwrap()),
            Type::BytesN(t) => ScVal::Bytes(vec![n; t.n as usize].try_into().unwrap()),
            Type::Address => ScVal::Address(ScAddress::Account(AccountId(
                PublicKey::PublicKeyTypeEd25519(Uint256([n; 32])),
            ))),
            Type::MuxedAddress => ScVal::Address(ScAddress::MuxedAccount(MuxedEd25519Account {
                id: n.into(),
                ed25519: Uint256([n; 32]),
            })),
            Type::Option(t) => self.sample(&t.value_type),
            Type::Vec(v) => vector(vec![self.sample(&v.element_type)]),
            Type::Map(m) => ScVal::Map(Some(
                vec![ScMapEntry {
                    key: self.sample(&m.key_type),
                    val: self.sample(&m.value_type),
                }]
                .try_into()
                .unwrap(),
            )),
            Type::Udt(t) => {
                for entry in self.spec {
                    match entry {
                        Entry::UdtStructV0(s) if s.name == t.name => {
                            let fields = s
                                .fields
                                .iter()
                                .map(|f| ScMapEntry {
                                    key: symbol(f.name.as_slice()),
                                    val: self.sample(&f.type_),
                                })
                                .collect::<Vec<_>>();
                            return ScVal::Map(Some(fields.try_into().unwrap()));
                        }
                        Entry::UdtEnumV0(e) if e.name == t.name => {
                            return ScVal::U32(e.cases[0].value)
                        }
                        Entry::UdtUnionV0(u) if u.name == t.name => {
                            return match &u.cases[0] {
                                Case::VoidV0(c) => vector(vec![symbol(c.name.as_slice())]),
                                Case::TupleV0(c) => {
                                    let mut fields = vec![symbol(c.name.as_slice())];
                                    fields.extend(c.type_.iter().map(|ty| self.sample(ty)));
                                    vector(fields)
                                }
                            }
                        }
                        _ => {}
                    }
                }
                panic!("unknown reference type {t:?}");
            }
            _ => panic!("add a representative value for new parameter type {ty:?}"),
        }
    }
}

struct Outcome {
    result: Result<ScVal, Error>,
    events: Vec<soroban_sdk::xdr::ContractEvent>,
    env: Env,
}

fn invoke(
    snapshot: &Snapshot,
    client: Option<&ContractId>,
    target: &ContractId,
    method: &ScSpecFunctionV0,
    arguments: &[ScVal],
) -> Outcome {
    let mut e = Env::from_snapshot(snapshot.clone());
    e.set_config(EnvTestConfig {
        capture_snapshot_at_drop: false,
    });
    e.mock_all_auths_allowing_non_root_auth();
    let address =
        Address::try_from_val(&e, &ScAddress::Contract(client.unwrap_or(target).clone())).unwrap();
    let name = method.name.0.to_utf8_string().unwrap();
    let args = soroban_sdk::Vec::from_iter(
        &e,
        arguments.iter().map(|v| Val::try_from_val(&e, v).unwrap()),
    );
    let outcome = e.try_invoke_contract::<Val, Error>(&address, &Symbol::new(&e, &name), args);
    let expected = match arguments {
        [] => ScVal::Void,
        [v] => v.clone(),
        many => vector(many.to_vec()),
    };
    let mut calls = 0;
    let events = e
        .host()
        .get_events()
        .unwrap()
        .0
        .into_iter()
        .filter(|trace| trace.event.type_ == ContractEventType::Contract && !trace.failed_call)
        .map(|trace| trace.event)
        .collect();
    for trace in e.host().get_diagnostic_events().unwrap().0 {
        if trace.event.type_ != ContractEventType::Diagnostic
            || trace.event.contract_id.as_ref() != client
        {
            continue;
        }
        let ContractEventBody::V0(body) = trace.event.body;
        if let [ScVal::Symbol(op), ScVal::Bytes(to), ScVal::Symbol(selector)] =
            body.topics.as_slice()
        {
            if op.0.as_slice() == b"fn_call" && to.0.as_slice() == target.0.as_slice() {
                assert_eq!(selector, &method.name, "method {name}");
                assert_eq!(body.data, expected, "arguments for {name}");
                calls += 1;
            }
        }
    }
    assert_eq!(
        calls, 1,
        "expected exactly one dispatch of {name} via {client:?}, received {outcome:?}"
    );
    let result = match outcome {
        Ok(Ok(value)) => Ok(ScVal::try_from_val(&e, &value).unwrap()),
        Err(Ok(error)) => Err(error),
        _ => panic!("undecodable result of {name}: {outcome:?}"),
    };
    Outcome {
        result,
        events,
        env: e,
    }
}

pub(super) fn compare(e: &Env, name: &str, client: &ContractId, target: &ContractId) {
    static CHECKED: LazyLock<Mutex<BTreeSet<String>>> = LazyLock::new(Default::default);
    if !CHECKED.lock().unwrap().insert(name.to_owned()) {
        return;
    }
    let snapshot = e.to_snapshot();
    let spec = soroban_spec::read::from_wasm(&reference(name)).unwrap();
    let mut outcomes = String::new();
    for entry in &spec {
        let Entry::FunctionV0(method) = entry else {
            continue;
        };
        let selector = method.name.0.to_utf8_string().unwrap();
        if selector.starts_with("__") {
            continue;
        }
        let mut inputs = Inputs {
            spec: &spec,
            seed: 0,
        };
        let args = method
            .inputs
            .iter()
            .map(|arg| inputs.sample(&arg.type_))
            .collect::<Vec<_>>();
        let direct = invoke(&snapshot, None, target, method, &args);
        let forwarded = invoke(&snapshot, Some(client), target, method, &args);
        assert_eq!(
            direct.result, forwarded.result,
            "return value or error from {name}.{selector}"
        );
        assert_eq!(
            direct.events, forwarded.events,
            "committed events from {name}.{selector}"
        );
        let state = direct.env.to_ledger_snapshot();
        assert!(
            state == forwarded.env.to_ledger_snapshot(),
            "ledger state after {name}.{selector}"
        );
        let kind = if direct.result.is_ok() {
            "return"
        } else {
            "reject"
        };
        let published = direct.events.len();
        let changed = u8::from(state != snapshot.ledger);
        outcomes.push_str(&format!(
            "{name}\t{selector}\t{kind}\t{published}\t{changed}\n"
        ));
    }
    if let Some(dir) = env::var_os("RATTLE_OZ_DISPATCH") {
        fs::write(PathBuf::from(dir).join(name), outcomes).unwrap();
    }
}
