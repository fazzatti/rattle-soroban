//! This profile is an interface and obligation checklist. The policy
//! belongs in explicit rules on bindings chosen by the author.
use super::*;

pub(in crate::soroban) fn check(p: &Program, name: &str) -> Res<()> {
    if name != "sep41@0.5.2" {
        return Err(format!(
            "unknown verification profile {name}. Available: sep41@0.5.2"
        ));
    }
    use Ty::{Address as A, MuxedAddress as M, Void, I128 as N, U32};
    for (id, inputs, output) in [
        ("allowance", vec![A, A], N),
        ("balance", vec![A], N),
        ("decimals", vec![], U32),
        ("name", vec![], Ty::String),
        ("symbol", vec![], Ty::String),
        ("approve", vec![A, A, N, U32], Void),
        ("transfer", vec![A, M, N], Void),
        ("transfer_from", vec![A, A, A, N], Void),
        ("burn", vec![A, N], Void),
        ("burn_from", vec![A, A, N], Void),
    ] {
        let method = p
            .methods
            .iter()
            .find(|m| m.name == id && p.defs.functions[id].public)
            .ok_or_else(|| format!("{name}: missing export {id}"))?;
        let sig = &p.defs.functions[id];
        if !sig.args.iter().map(|(_, t)| t).eq(inputs.iter()) || sig.ret != output {
            return Err(format!("{name}: unexpected signature for {id}"));
        }
        let has = |kind| method.rules.iter().any(|r| r.kind == kind);
        for kind in ["requires", "reads", "ensures"] {
            if !has(kind) {
                return Err(format!("{name}: {id} needs {kind}"));
            }
        }
        if output == Void {
            if method.iteration.is_some() {
                return Err(format!("{name}: {id} needs one whole-method trace"));
            }
            let auth = method
                .rules
                .iter()
                .filter(|r| r.kind == "requires_auth")
                .flat_map(|r| &r.effects)
                .collect::<Vec<_>>();
            if !matches!(&auth[..], [e] if e.when.is_empty() && e.args == [Step::Get(0)]
                && matches!(&e.op, Op::Host(h) if h == "require_auth"))
            {
                return Err(format!(
                    "{name}: {id} must request authorization from its first argument"
                ));
            }
            for kind in ["modifies", "traps_if", "emits"] {
                if !method
                    .rules
                    .iter()
                    .any(|r| r.kind == kind && (kind == "traps_if" || !r.effects.is_empty()))
                {
                    return Err(format!("{name}: {id} needs {kind}"));
                }
            }
        }
    }
    Ok(())
}
