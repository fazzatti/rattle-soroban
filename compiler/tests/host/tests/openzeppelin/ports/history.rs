//! The seed and step determine the next input, independent of both results.
use super::{Error, Pair, ScVal};
use soroban_sdk::testutils::Ledger;

pub(super) struct History {
    seed: u64,
    state: u64,
    step: u32,
    saw_success: bool,
    saw_rejection: bool,
}

impl History {
    pub(super) fn new(seed: u64) -> Self {
        Self {
            seed,
            state: seed,
            step: 0,
            saw_success: false,
            saw_rejection: false,
        }
    }

    pub(super) fn advance(&mut self, pair: &Pair<'_>, step: u32) -> u32 {
        self.step = step;
        let ledger = 100 + step / 4;
        pair.e.ledger().set_sequence_number(ledger);
        pair.other.ledger().set_sequence_number(ledger);
        ledger
    }

    pub(super) fn index(&mut self, choices: usize) -> usize {
        // A fixed linear congruential sequence keeps the trace reproducible.
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.state >> 32) as usize % choices
    }

    pub(super) fn pick<T: Copy>(&mut self, choices: &[T]) -> T {
        choices[self.index(choices.len())]
    }

    pub(super) fn deadline(&mut self, ledger: u32) -> u32 {
        self.pick(&[0, ledger - 1, ledger, ledger + 2, ledger + 500, u32::MAX])
    }

    // Pair::compare already checked the exact values, errors and effects.
    // Require every history to include successful calls and rollbacks.
    pub(super) fn record(&mut self, result: Result<ScVal, Error>) {
        self.saw_success |= result.is_ok();
        self.saw_rejection |= result.is_err();
    }

    pub(super) fn finish(self) {
        assert!(self.saw_success, "all calls failed");
        assert!(self.saw_rejection, "no rejections exercised");
    }
}

impl Drop for History {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("History seed {}, zero-based step {}", self.seed, self.step);
        }
    }
}
