//! Stellar Core v30.0.0, InvokeHostFunctionOpFrame.cpp, metricsEvent and
//! maybePopulateMetricsInDiagnosticEvents. Disabled diagnostics yield no
//! counters. A measured zero is distinct from an absent counter.
use std::collections::BTreeMap;
use stellar_xdr::{ContractEventBody, ContractEventType, DiagnosticEvent, ScVal};

/// Extract Core's unsigned counters from a successful transaction's diagnostics.
pub fn counters(events: &[DiagnosticEvent]) -> Result<BTreeMap<String, u64>, String> {
    let mut result = BTreeMap::new();
    for diagnostic in events {
        let event = &diagnostic.event;
        if !diagnostic.in_successful_contract_call
            || event.type_ != ContractEventType::Diagnostic
            || event.contract_id.is_some()
        {
            continue;
        }
        let ContractEventBody::V0(body) = &event.body;
        let topics = body.topics.as_slice();
        if !matches!(topics.first(), Some(ScVal::Symbol(s)) if s.0.as_slice() == b"core_metrics") {
            continue;
        }
        let ([_, ScVal::Symbol(label)], ScVal::U64(value)) = (topics, &body.data) else {
            return Err("expected a Core metric symbol and unsigned 64-bit value".into());
        };
        let name =
            std::str::from_utf8(label.0.as_slice()).map_err(|_| "invalid Core metric name")?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err("invalid Core metric name".into());
        }
        if result.insert(name.to_owned(), *value).is_some() {
            return Err(format!("duplicate Core metric {name}"));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stellar_xdr::{ContractEvent, ContractEventV0, ContractId, Hash, ScString, ScSymbol};

    fn symbol(s: &str) -> ScVal {
        ScVal::Symbol(ScSymbol(s.try_into().unwrap()))
    }

    fn diagnostic(topics: Vec<ScVal>, data: ScVal) -> DiagnosticEvent {
        DiagnosticEvent {
            in_successful_contract_call: true,
            event: ContractEvent {
                type_: ContractEventType::Diagnostic,
                body: ContractEventBody::V0(ContractEventV0 {
                    topics: topics.try_into().unwrap(),
                    data,
                }),
                ..Default::default()
            },
        }
    }

    fn metric(label: &str, value: u64) -> DiagnosticEvent {
        diagnostic(
            vec![symbol("core_metrics"), symbol(label)],
            ScVal::U64(value),
        )
    }

    #[test]
    fn retains_each_unsigned_counter_without_rounding_or_filling_in_absent_values() {
        assert!(counters(&[]).unwrap().is_empty());
        let events = [
            metric("mem_byte", 0),
            metric("max_emit_event_byte", 217),
            metric("cpu_insn", u64::MAX),
            metric("invoke_time_nsecs", 37),
        ];
        assert_eq!(
            counters(&events).unwrap(),
            BTreeMap::from([
                ("cpu_insn".into(), u64::MAX),
                ("invoke_time_nsecs".into(), 37),
                ("max_emit_event_byte".into(), 217),
                ("mem_byte".into(), 0),
            ])
        );
    }

    #[test]
    fn ignores_other_sources_before_matching_or_validating_counters() {
        let mut failed = metric("cpu_insn", 1);
        failed.in_successful_contract_call = false;
        let mut foreign = metric("cpu_insn", 2);
        foreign.event.contract_id = Some(ContractId(Hash([0; 32])));
        let mut ordinary = metric("cpu_insn", 3);
        ordinary.event.type_ = ContractEventType::Contract;
        let mut system = diagnostic(vec![symbol("core_metrics")], ScVal::Void);
        system.event.type_ = ContractEventType::System;
        let events = [
            failed,
            foreign,
            ordinary,
            system,
            diagnostic(vec![], ScVal::Void),
            diagnostic(
                vec![ScVal::String(ScString("core_metrics".try_into().unwrap()))],
                ScVal::Void,
            ),
            diagnostic(vec![symbol("core_metrics_extra")], ScVal::Void),
            diagnostic(vec![symbol("log"), symbol("core_metrics")], ScVal::Void),
            metric("cpu_insn", 4),
        ];
        assert_eq!(
            counters(&events).unwrap(),
            BTreeMap::from([("cpu_insn".into(), 4)])
        );
    }

    #[test]
    fn malformed_or_repeated_tagged_values_invalidate_the_entire_sample() {
        let tagged = || vec![symbol("core_metrics"), symbol("mem_byte")];
        for bad in [
            diagnostic(vec![symbol("core_metrics")], ScVal::U64(1)),
            diagnostic(vec![symbol("core_metrics"), ScVal::U32(1)], ScVal::U64(2)),
            diagnostic(
                vec![
                    symbol("core_metrics"),
                    ScVal::Symbol(ScSymbol([0xff].try_into().unwrap())),
                ],
                ScVal::U64(1),
            ),
            diagnostic(
                vec![symbol("core_metrics"), symbol("mem_byte"), ScVal::Void],
                ScVal::U64(1),
            ),
            diagnostic(tagged(), ScVal::I64(1)),
            diagnostic(tagged(), ScVal::I64(-1)),
            diagnostic(tagged(), ScVal::U32(1)),
            metric("", 1),
            metric("bad-name", 1),
            metric("cpu_insn", 5),
            metric("cpu_insn", 6),
        ] {
            assert!(counters(&[metric("cpu_insn", 5), bad]).is_err());
        }
    }
}
