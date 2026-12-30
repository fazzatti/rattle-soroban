//! Conditional transaction theorem for the regulated-vault example.
//! Addresses and the redemption amount are symbolic. Initial storage,
//! enrollment changes, configuration, clock and authorizations are explicit.
use super::*;
use trace::{Action::*, Trace};

const DEPOSIT: u32 = 20_000_000;
const ISSUED: u32 = 100_000_000;

fn number(n: u32) -> Value {
    Value::atom(Ty::I128, Int::from(n))
}
fn country(n: u32) -> Value {
    Value::atom(Ty::U32, Int::from(n))
}
fn until() -> Value {
    Value::atom(Ty::U64, Int::from(2_000))
}
fn account(name: &str) -> Value {
    Value::atom(Ty::Address, Int::new_const(name))
}

struct Trial {
    role: Role,
    name: &'static str,
    args: Vec<Value>,
    error: Option<u32>,
    result: Value,
    trace: Trace,
}

struct Run<'a> {
    world: World<'a>,
    // Fresh symbols may be shared by a parent and its child only through
    // actual argument passing. Independent transactions receive new names.
    fresh: usize,
    assumptions: Vec<Bool>,
    amount: Value,
    report: Vec<String>,
    evidence: Vec<archive::Transition>,
}

pub(super) fn endpoints(
    domain: &[Bool],
    amount: &Int,
    label: &str,
) -> Check<Vec<(u32, Vec<Bool>)>> {
    let mut endpoints = vec![];
    for n in [1, DEPOSIT] {
        let witness = solve::solver(domain, &amount.eq(n))?;
        if !crate::verifier::satisfiable(&witness, label)? {
            return Err(format!("{label}: unreachable redemption {n}").into());
        }
        endpoints.push((n, witness.get_assertions()));
    }
    Ok(endpoints)
}

fn distinct(values: &[Value]) -> Bool {
    let mut constraints = vec![];
    for (i, value) in values.iter().enumerate() {
        for previous in &values[..i] {
            constraints.push(previous.eq(value).not());
        }
    }
    all(&constraints)
}

impl<'a> Run<'a> {
    fn start(modules: &'a Modules) -> Res<Self> {
        let mut world = World {
            modules,
            journal: vec![],
            role: Vault,
            offset: 0,
            routes: vec![],
        };
        let (alice, bob, issuer) = (account("Alice"), account("Bob"), account("Issuer"));
        let ids = distinct(&[
            Vault.address(),
            Asset.address(),
            Policy.address(),
            alice.clone(),
            bob,
            issuer.clone(),
        ]);
        let amount = Value::atom(Ty::I128, Int::new_const("redemption"));
        let assumptions = vec![
            ids,
            amount.raw.gt(0),
            amount.raw.le(DEPOSIT),
            Int::new_const("get_ledger_timestamp").eq(1_000),
            Int::new_const("get_ledger_sequence").eq(100),
            Int::new_const("get_max_live_until_ledger").eq(1_000_100),
        ];
        for (role, slot, value) in [
            (Vault, "Supply", number(0)),
            (Vault, "Asset", Asset.address()),
            (Vault, "Virtual", number(1)),
            (Asset, "Supply", number(ISSUED)),
            (Asset, "Paused", Value::boolean(boolean(false))),
            (Asset, "Verifier", Policy.address()),
            (Asset, "Compliance", Policy.address()),
            (Policy, "Token", Asset.address()),
            (Policy, "Issuer", issuer),
            (Policy, "Issued", number(ISSUED)),
        ] {
            world.seed(role, slot, &[], value)?;
        }
        world.seed(
            Asset,
            "Balance",
            std::slice::from_ref(&alice),
            number(ISSUED),
        )?;
        world.seed(Policy, "Country", std::slice::from_ref(&alice), country(1))?;
        world.seed(Policy, "ValidUntil", &[alice], until())?;
        world.seed(
            Policy,
            "Permitted",
            &[country(1)],
            Value::boolean(boolean(true)),
        )?;
        Ok(Self {
            world,
            fresh: 0,
            assumptions,
            amount,
            report: vec![],
            evidence: vec![],
        })
    }

    fn step(mut self, title: &str, mut trial: Trial) -> Check<Self> {
        let p = self.world.modules.get(trial.role);
        let m = entry(p, trial.name, &mut trial.args)?;
        self.world.role = trial.role;
        let begin = self.world.journal.len();
        let mut x = Execution::new(p, m, None, None);
        x.fresh = self.fresh;
        x.args = trial.args.clone();
        x.linked = Some(self.world);
        x.result = x.invoke(m, trial.args, boolean(true))?;
        let mut properties = trace::check(&mut x, begin, trial.trace)?;
        let ok = all(&x.guards);
        let returned_error = x.has_wire_tag(&x.result, &Ty::Error);
        let committed = all(&[ok.clone(), returned_error.not()]);
        if let Some(code) = trial.error {
            let matches = x
                .failures
                .iter()
                .filter(|f| f.role == Some(Policy))
                .map(|f| {
                    all(&[
                        all(&x.guards[..f.prefix]),
                        f.active.clone(),
                        f.word.eq(outcomes::contract_word(&Int::from(code))),
                    ])
                })
                .collect::<Vec<_>>();
            properties.push((
                format!("first refusal by policy with code {code}"),
                any(&matches),
            ));
            properties.push(("no committed effects".into(), committed.not()));
            properties.extend(
                x.linked
                    .as_mut()
                    .unwrap()
                    .rollback_checks(begin, &committed),
            );
        } else {
            properties.push(("successful call".into(), committed.clone()));
            properties.push((
                "return value".into(),
                all(&[
                    boolean(trial.result.ty == x.result.ty),
                    trial.result.eq(&x.result),
                ]),
            ));
        }
        self.assumptions.extend(x.domain);
        let label = format!("linked {title}");
        // Both ends of the interval, including the independent host fixture,
        // must remain feasible. Neither probe narrows the universal proof.
        let endpoints = endpoints(&self.assumptions, &self.amount.raw, &label)?;
        let violation = any(&properties
            .iter()
            .map(|(_, claim)| claim.not())
            .collect::<Vec<_>>());
        let solver = solve::solver(&self.assumptions, &violation)?;
        if crate::verifier::satisfiable(&solver, &label)? {
            let model = solver.get_model().unwrap();
            let detail = properties
                .iter()
                .find(|(_, q)| model.eval(q, true).unwrap().as_bool() == Some(false))
                .unwrap();
            return Err(format!(
                "{label}: {} failed at redemption {}",
                detail.0,
                model.eval(&self.amount.raw, true).unwrap()
            )
            .into());
        }
        // Only a proved successful invocation can carry state to the next
        // step. The host discards the whole journal on uncaught failure,
        // including nested storage renewals and business events.
        self.evidence.push(archive::Transition {
            title: title.to_owned(),
            committed: trial.error.is_none(),
            obligations: properties.iter().map(|(name, _)| name.clone()).collect(),
            violation: solver.get_assertions(),
            endpoints,
        });
        self.fresh = x.fresh;
        self.world = x.linked.unwrap();
        if trial.error.is_some() {
            self.world.journal.truncate(begin);
        }
        self.world.routes.clear();
        self.report
            .push(format!("{title} · {} checks", properties.len()));
        Ok(self)
    }

    fn enroll(self, name: &str, who: Value, n: u32) -> Check<Self> {
        let arguments = vec![who.clone(), country(n), until()];
        self.step(
            name,
            Trial {
                role: Policy,
                name: "set_eligibility",
                args: arguments.clone(),
                error: None,
                result: Value::void(),
                trace: vec![
                    (Policy, Authorize, vec![account("Issuer")]),
                    (Policy, Write("Country"), vec![who.clone(), country(n)]),
                    (Policy, Write("ValidUntil"), vec![who, until()]),
                    (Policy, Event("Eligibility"), arguments),
                ],
            },
        )
    }

    fn deposit(self, allowed: bool) -> Check<Self> {
        let (a, v, n) = (account("Alice"), Vault.address(), number(DEPOSIT));
        let mut trace = vec![
            (Vault, Authorize, vec![a.clone()]),
            (Vault, Call("balance"), vec![Asset.address(), v.clone()]),
        ];
        token(&mut trace, &a, &v, &number(ISSUED), &n, allowed);
        if allowed {
            trace.extend([
                (Vault, Write("Shares"), vec![a.clone(), n.clone()]),
                (Vault, Write("Supply"), vec![n.clone()]),
                (
                    Vault,
                    Event("Deposit"),
                    vec![a.clone(), a.clone(), a.clone(), n.clone(), n.clone()],
                ),
            ]);
        }
        self.step(
            if allowed {
                "deposit · Alice authorizes the asset child"
            } else {
                "ineligible pool · error 3"
            },
            Trial {
                role: Vault,
                name: "deposit",
                args: vec![n.clone(), a.clone(), a.clone(), a],
                error: (!allowed).then_some(3),
                result: n,
                trace,
            },
        )
    }

    fn handoff(self) -> Check<Self> {
        let (a, b, n) = (account("Alice"), account("Bob"), number(DEPOSIT));
        self.step(
            "shares transferred to ineligible Bob",
            Trial {
                role: Vault,
                name: "transfer",
                args: vec![a.clone(), b.clone(), n.clone()],
                error: None,
                result: Value::void(),
                trace: vec![
                    (Vault, Authorize, vec![a.clone()]),
                    (Vault, Write("Shares"), vec![a.clone(), number(0)]),
                    (Vault, Write("Shares"), vec![b.clone(), n.clone()]),
                    (Vault, Event("Transfer"), vec![a, b, n]),
                ],
            },
        )
    }

    fn redeem(self, error: Option<u32>) -> Check<Self> {
        let (b, v, n) = (account("Bob"), Vault.address(), self.amount.clone());
        let left = Value::atom(Ty::I128, Int::from(DEPOSIT) - &n.raw);
        let quote = || (Vault, Call("balance"), vec![Asset.address(), v.clone()]);
        let mut trace = vec![
            (Vault, Authorize, vec![b.clone()]),
            quote(),
            quote(),
            (Vault, Write("Shares"), vec![b.clone(), left.clone()]),
            (Vault, Write("Supply"), vec![left]),
        ];
        token(&mut trace, &v, &b, &number(DEPOSIT), &n, error.is_none());
        if error.is_none() {
            trace.push((
                Vault,
                Event("Withdraw"),
                vec![b.clone(), b.clone(), b.clone(), n.clone(), n.clone()],
            ));
        }
        let title = match error {
            None => "eligible retry · one debit and one payout",
            Some(3) => "missing grant · error 3 and rollback",
            Some(_) => "disallowed country · error 4 and rollback",
        };
        self.step(
            title,
            Trial {
                role: Vault,
                name: "redeem",
                args: vec![n.clone(), b.clone(), b.clone(), b],
                error,
                result: n,
                trace,
            },
        )
    }
}

// The expected trace includes the two snapshots before movement. The
// direct invoker satisfies require_auth on the outbound leg and callback.
fn token(trace: &mut Trace, from: &Value, to: &Value, start: &Value, n: &Value, allowed: bool) {
    trace.extend([
        (
            Vault,
            Call("transfer"),
            vec![Asset.address(), from.clone(), to.clone(), n.clone()],
        ),
        (Asset, Authorize, vec![from.clone()]),
        (
            Asset,
            Call("verify_identity"),
            vec![Policy.address(), from.clone()],
        ),
        (
            Asset,
            Call("verify_identity"),
            vec![Policy.address(), to.clone()],
        ),
    ]);
    if allowed {
        let left = Value::atom(Ty::I128, &start.raw - &n.raw);
        trace.extend([
            (Asset, Write("Balance"), vec![from.clone(), left]),
            (Asset, Write("Balance"), vec![to.clone(), n.clone()]),
            (
                Asset,
                Notify,
                vec![
                    from.clone(),
                    to.clone(),
                    start.clone(),
                    number(0),
                    n.clone(),
                ],
            ),
            (Policy, Authorize, vec![Asset.address()]),
            (Policy, Daily, vec![from.clone(), n.clone()]),
            (
                Asset,
                Event("Transfer"),
                vec![from.clone(), to.clone(), n.clone()],
            ),
        ]);
    }
}

pub(super) fn prove(
    modules: &Modules,
    report: &mut Vec<String>,
) -> Check<Vec<archive::Transition>> {
    let run = Run::start(modules)?
        .deposit(false)?
        .enroll("enroll pool", Vault.address(), 1)?
        .deposit(true)?
        .handoff()?
        .redeem(Some(3))?
        .enroll("grant country 2", account("Bob"), 2)?
        .redeem(Some(4))?
        .enroll("grant country 1", account("Bob"), 1)?
        .redeem(None)?;
    report.extend(run.report);
    report.push("For distinct roles, 1..=20,000,000 units, unit price, no other activity, fixed code and bindings, timestamp 1000, assumed host rollback, successful authorization and sufficient resources.".into());
    Ok(run.evidence)
}
