#![no_std]
use soroban_sdk::{
    contract, contractimpl, log, logs::Logs, symbol_short, Env, IntoVal, Symbol, Val,
};

const KEY: Symbol = symbol_short!("checked");
const TRACE: &str = "reading {}";

#[contract]
pub struct Diagnostics;

impl Diagnostics {
    fn mark(e: &Env, n: u32) -> u32 {
        e.storage().instance().set(&KEY, &n);
        n
    }
}

#[contractimpl]
impl Diagnostics {
    pub fn quiet(e: Env, n: u32) -> bool {
        log!(&e, "attempt {}", Self::mark(&e, n));
        debug_assert!(Self::mark(&e, 0) != n);
        debug_assert_eq!(Self::mark(&e, 1), n);
        debug_assert_ne!(Self::mark(&e, 2), n);
        e.storage().instance().has(&KEY)
    }

    pub fn direct(e: Env, n: u32) -> u32 {
        e.logs()
            .add("attempt {}", &[Self::mark(&e, n).into_val(&e)]);
        e.storage().instance().get(&KEY).unwrap()
    }

    /// Direct arguments run in order. The release macro skips its write.
    pub fn observe(e: Env, n: u32) -> (u32, bool) {
        let message: &'static str = TRACE;
        let words: &[Val] = &[n.into_val(&e)];
        let mut seen = 0u32;
        Logs::add(
            &e.logs(),
            {
                seen += 1;
                message
            },
            &words[{
                seen = seen * 10 + 2;
                0
            }..],
        );
        log!(&e, "skipped", message, Self::mark(&e, n));
        (seen, e.storage().instance().has(&KEY))
    }

    pub fn check(e: Env, n: u32, expected: u32) -> u32 {
        assert_eq!(Self::mark(&e, n), expected, "wrong value");
        assert_ne!(0, n);
        n
    }

    pub fn stop(n: u32) -> u32 {
        if n == 0 {
            panic!("zero");
        }
        n
    }
}
