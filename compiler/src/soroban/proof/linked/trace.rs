//! A single order across nested calls, authorization, value writes and
//! contract events. Local method proofs check each category separately.
use super::*;

pub(super) enum Action {
    Authorize,
    Call(&'static str),
    Event(&'static str),
    Write(&'static str),
    Notify,
    Daily,
}

pub(super) type Trace = Vec<(Role, Action, Vec<Value>)>;

fn event_layout(name: &str, event: &Event) -> bool {
    use stellar_xdr::ScSpecEventDataFormat::*;
    let (topic, n, format, fields) = match name {
        "Transfer" => ("transfer", 2, SingleValue, "from to amount"),
        "Deposit" => ("deposit", 3, Map, "operator from receiver assets shares"),
        "Withdraw" => ("withdraw", 3, Map, "operator receiver owner assets shares"),
        "Eligibility" => ("eligibility", 1, Vec, "account country until"),
        _ => return false,
    };
    // The SDK defaults sparse=true. It can only omit an optional field
    // in a map. These schemas have required fields only, in each case
    // checked against the concrete expected values by same().
    event
        .fields
        .iter()
        .all(|(_, ty)| !matches!(ty, Ty::Option(_)))
        && event.prefixes == [topic]
        && event.topics.iter().copied().eq(0..n)
        && event.format == format
        && event
            .fields
            .iter()
            .map(|f| f.0.as_str())
            .eq(fields.split_whitespace())
}

fn same(actual: &[Value], expected: &[Value]) -> Bool {
    if actual.len() != expected.len() {
        return boolean(false);
    }
    let checks = actual
        .iter()
        .zip(expected)
        .map(|(x, y)| {
            if x.ty == y.ty {
                return x.eq(y);
            }
            if let (Ty::MuxedAddress, Ty::Address, Term::Wrapped(a)) = (&x.ty, &y.ty, &*x.term) {
                return a.eq(y);
            }
            boolean(false)
        })
        .collect::<Vec<_>>();
    all(&checks)
}

fn snapshot(value: &Value, owner: &Value, balance: &Value) -> Bool {
    all(&[
        execute::field(value, "address").eq(&owner.raw),
        execute::field(value, "balance").eq(&balance.raw),
        execute::field(value, "frozen").eq(0),
    ])
}

fn matches(
    world: &World<'_>,
    log: &Log,
    expected: &Trace,
    pos: &Int,
    standard: &Value,
) -> Res<Bool> {
    use Action::*;
    let mut choices = vec![];
    let e = &log.effect;
    for (i, (role, kind, args)) in expected.iter().enumerate() {
        if log.role != *role {
            continue;
        }
        let matched = match (kind, &e.op) {
            (Authorize, Op::Host(h)) if h == "require_auth" => same(&e.args, args),
            (Call(name), Op::External(c)) if c.method.as_deref() == Some(name) => {
                same(&e.args, args)
            }
            (Event(id), Op::Event(n))
                if id == n && event_layout(n, &world.modules.get(*role).defs.events[n]) =>
            {
                same(&e.args, args)
            }
            (Write(id), Op::Storage(k, m)) if m == "set" && world.modules.key(*role, id)? == *k => {
                same(&e.args, args)
            }
            (Daily, Op::Storage(k, m))
                if m == "set" && world.modules.key(Policy, "Sent")? == *k && e.args.len() == 2 =>
            {
                let pair = &e.args[0];
                all(&[
                    execute::field(pair, "0").eq(&args[0].raw),
                    execute::field(pair, "1").eq(0),
                    e.args[1].eq(&args[1]),
                ])
            }
            (Notify, Op::External(c))
                if c.method.as_deref() == Some("transferred") && e.args.len() == 6 =>
            {
                let a = &e.args;
                all(&[
                    a[0].eq(&Policy.address()),
                    snapshot(&a[1], &args[0], &args[2]),
                    snapshot(&a[2], &args[1], &args[3]),
                    a[3].eq(&args[4]),
                    execute::field(&a[4], "0").eq(&standard.raw),
                    a[5].eq(&Asset.address()),
                ])
            }
            _ => continue,
        };
        choices.push(all(&[pos.eq(i as u64), matched]));
    }
    Ok(any(&choices))
}

pub(super) fn check(
    x: &mut Execution<'_>,
    begin: usize,
    expected: Trace,
) -> Res<Vec<(String, Bool)>> {
    let standard = x.known_symbol(b"Standard").unwrap();
    let w = x.linked.as_ref().unwrap();
    let mut checks = vec![("all dynamic targets".into(), all(&w.routes))];
    let mut position = Int::from(0);
    for (index, log) in w.journal.iter().enumerate().skip(begin) {
        let e = &log.effect;
        let live = all(&[e.active.clone(), all(&x.guards[..e.prefix])]);
        if let Op::Storage(k, m) = &e.op {
            if e.op.category() == "reads" {
                continue;
            }
            if m == "extend_ttl" {
                let slot = &w.modules.get(log.role).defs.storage[k];
                let (keys, ttl) = e.args.split_at(slot.keys.len());
                let present = w.lookup(log.role, k, keys, index).0.test();
                let valid = all(&[
                    present,
                    boolean(slot.domain == 1),
                    ttl[0].raw.eq(501_120),
                    ttl[1].raw.eq(518_400),
                ]);
                checks.push((
                    format!("live persistent renewal of {k}"),
                    live.implies(valid),
                ));
                continue;
            }
        }
        let relation = matches(w, log, &expected, &position, &standard)?;
        checks.push((
            format!("request {index} {:?} {:?}", log.role, e.op),
            live.implies(relation),
        ));
        position += live.ite(&Int::from(1), &Int::from(0));
    }
    checks.push((
        "complete ordered trace".into(),
        position.eq(expected.len() as u64),
    ));
    Ok(checks)
}
