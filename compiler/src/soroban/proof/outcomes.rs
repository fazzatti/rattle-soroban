//! Soroban contract errors are observable by the caller. A trap and a
//! returned error both rule out success, but only the latter (or an explicit
//! panic with a contract code) can discharge a typed rejection promise.
use super::*;

pub(super) struct Failure {
    pub(super) prefix: usize,
    pub(super) role: Option<linked::Role>,
    pub(super) active: Bool,
    pub(super) word: Int,
}

pub(super) fn contract_word(code: &Int) -> Int {
    code * (1i64 << 32) + 3
}

fn error_word(ty: &Ty, code: Int) -> Int {
    if *ty == Ty::Error {
        code
    } else {
        contract_word(&code)
    }
}

impl Execution<'_> {
    // Failure is observable only if *all* guards up to this operation held.
    // A later check after an earlier failure cannot explain that failure.
    pub(super) fn record_failure(&mut self, active: Bool, word: Int) {
        if self.phase == Phase::Body && self.trial.is_none() {
            self.failures.push(Failure {
                prefix: self.guards.len(),
                role: self.linked.as_ref().map(|w| w.role),
                active,
                word,
            });
        }
    }

    pub(super) fn guarded_error(&mut self, live: &Bool, code: Option<u32>, args: &[Value]) {
        let word = match code {
            Some(i) => contract_word(&Int::from(i)),
            None => error_word(&args[1].ty, args[1].raw.clone()),
        };
        self.record_failure(all(&[live.clone(), args[0].test().not()]), word);
    }

    pub(super) fn returned_error(&mut self, failed: &Bool) {
        if let Ty::Result(_, error) = &self.result.ty {
            let raw = function(
                &format!("unbox_{error:?}"),
                std::slice::from_ref(&self.result),
            );
            self.record_failure(failed.clone(), error_word(error, raw));
        }
    }

    pub(super) fn first_error(&self, code: u32) -> Bool {
        let expected = contract_word(&Int::from(code));
        let matching = self
            .failures
            .iter()
            .map(|failure| {
                all(&[
                    all(&self.guards[..failure.prefix]),
                    failure.active.clone(),
                    failure.word.eq(&expected),
                ])
            })
            .collect::<Vec<_>>();
        any(&matching)
    }

    pub(super) fn rejections(&mut self, rule: &Rule, prior: &mut Vec<Bool>) -> Res<()> {
        for case in &rule.effects {
            let Op::Guard(Some(code), _) = case.op else {
                return Err("rejects requires a concrete contract error".into());
            };
            let selected = self.spec(&case.when, Phase::Case)?.pop().unwrap().test();
            let matching = self.first_error(code);
            let label = format!("{} must return contract error {code}", effects::label(rule));
            self.obligations.push(Obligation {
                origin: Origin::Rule(self.current_rule),
                label: label.clone(),
                holds: selected.implies(all(&[any(prior).not(), matching.clone()])),
            });
            self.witnesses
                .push((label, all(&[selected.clone(), matching])));
            prior.push(selected);
        }
        Ok(())
    }
}
