//! External call adapters for the protocol-30 d:_ and d:0 imports.
//! Check all exports of the clients and cross parity fixtures, plus a
//! three-argument method where two inputs share a wire type. Observe
//! the arguments of failed calls as well as successful ones. Callee
//! behavior, handle resolution and rollback belong to the host tests.
use super::ledger::mismatch;
use super::*;
use wasm::Reply;

const CLIENTS: &str = include_str!("../parity/clients/contract.rt");
const CROSS: &str = include_str!("../parity/cross/contract.rt");

#[test]
fn a_nested_public_check_after_a_typed_call_preserves_the_first_error() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{assert_with_error,contract,contractimpl,contracterror,contractclient,Env,Address};
        #[contracterror] #[derive(Copy,Clone,Debug,Eq,PartialEq)] #[repr(u32)]
        pub enum Failure { Stale=7, Outdated=9 }
        #[contractclient(name = "RateClient")]
        pub trait Rate { fn quote(e:Env, units:u32)->u32; }
        #[contract] pub struct Router;
        #[contractimpl] impl Router {
            pub fn read(e:Env,target:Address,n:u32)->u32
                calls { RateClient::new(&e,&target).quote(&n) }
            {
                let value=RateClient::new(&e,&target).quote(&n);
                assert_with_error!(&e,value!=0,Failure::Stale);
                value
            }
            pub fn run(e:Env,target:Address,n:u32)->u32
                calls { RateClient::new(&e,&target).quote(&n) }
            {
                let value=Self::read(e.clone(),target,n);
                assert_with_error!(&e,value!=1,Failure::Outdated);
                value
            }
        }"#,
    );
    let module = Module::with_imports(&bytes, &[("d", "_", 3), ("v", "g", 2)]);
    for export in ["read", "run"] {
        let inputs = ["target", "amount"].map(raw);
        let mut s = Script::new(Bool::and(&[tag(&inputs[0], 77), tag(&inputs[1], 4)]), 1, 0);
        let vector = s.vector(&yes(), &inputs[1..]);
        let reply = s.invoke(0, &[inputs[0].clone(), symbol("quote"), vector]);
        s.require(tag(&reply, 4));
        let fallback = if export == "run" {
            reply.eq(num(1)).ite(&error(9), &reply)
        } else {
            reply.clone()
        };
        let expected = reply.eq(num(0)).ite(&error(7), &fallback);
        unsat(export, s.violation(&module, export, &inputs, expected));
    }
}

fn client(method: &str, output: &str, result: &str, via_alias: bool) -> Vec<u8> {
    let (alias, declaration) = if via_alias {
        ("pub type Reply = Result<u32, Status>;", "Reply")
    } else {
        ("", "Result<u32, Status>")
    };
    artifact(&format!(
        r#"#![dialect(Rust)]
        #![soroban]
        use soroban_sdk::{{contract, contractclient, contractimpl, contracterror, Address, Env}};
        #[contracterror] #[derive(Copy, Clone, Debug, Eq, PartialEq)] #[repr(u32)]
        pub enum Status {{ Paused = 4, Stale = 35 }}
        {alias}
        #[contractclient(name = "QuoteClient")]
        pub trait Quotes {{
            fn quote(e: Env, asset: Address, units: u32, cap: u32) -> {declaration};
        }}
        #[contract] pub struct Router;
        #[contractimpl] impl Router {{
            pub fn run(e:Env, target:Address, asset:Address, units:u32, cap:u32) -> {output}
                calls {{ QuoteClient::new(&e,&target).{method}(&asset,&units,&cap) }}
            {{
                let client = QuoteClient::new(&e,&target);
                let call = client.{method}(&asset,&units,&cap);
                {result}
            }}
        }}
    "#
    ))
}

// All input and invocation reply words are arbitrary. The host returns
// opaque VecObject handles for successful allocations and the corresponding
// fields on reads. Every host call, including each projection, can trap.
fn raw(name: &str) -> BV {
    BV::new_const(name, 64)
}
fn tag(x: &BV, n: u32) -> Bool {
    x.extract(31, 0).eq(u32v(n))
}
fn low_byte(x: &BV, n: u64) -> Bool {
    x.extract(7, 0).eq(BV::from_u64(n, 8))
}
fn yes() -> Bool {
    Bool::from_bool(true)
}
fn num(n: u32) -> BV {
    u32v(n).concat(u32v(4))
}
fn symbol(name: &str) -> BV {
    word(
        soroban_env_common::Symbol::try_from_small_str(name)
            .unwrap()
            .to_val()
            .get_payload(),
    )
}

struct Request {
    enabled: Bool,
    args: Vec<BV>,
    memory: Vec<BV>,
}
struct Script {
    live: Bool,
    pack_import: usize,
    get_import: usize,
    offsets: [u32; 4],
    replies: Vec<Reply>,
    expected: Vec<Request>,
}
impl Script {
    fn new(valid: Bool, pack_import: usize, get_import: usize) -> Self {
        Self {
            live: valid,
            pack_import,
            get_import,
            offsets: [0; 4],
            replies: vec![],
            expected: vec![],
        }
    }
    fn clients(valid: Bool) -> Self {
        // One, two and three word scratch ranges in the clients fixture.
        Self {
            offsets: [0, 0, 8, 24],
            ..Self::new(valid, 7, 1)
        }
    }
    fn step(&mut self, import: usize, guard: &Bool, args: &[BV], memory: &[BV], result: &BV) {
        let trap = Bool::new_const(format!("host_failure_{}", self.replies.len()));
        let enabled = Bool::and(&[self.live.clone(), guard.clone()]);
        self.live = Bool::and(&[self.live.clone(), Bool::or(&[guard.not(), trap.not()])]);
        self.expected.push(Request {
            enabled,
            args: args.to_vec(),
            memory: memory.to_vec(),
        });
        self.replies.push(Reply {
            import,
            word: result.clone(),
            trap,
        });
    }
    fn require(&mut self, condition: Bool) {
        self.live = Bool::and(&[self.live.clone(), condition]);
    }
    fn vector(&mut self, guard: &Bool, values: &[BV]) -> BV {
        let handle = BV::new_const(format!("vector_{}", self.replies.len()), 32).concat(u32v(75));
        self.step(
            self.pack_import,
            guard,
            &[num(self.offsets[values.len()]), num(values.len() as u32)],
            values,
            &handle,
        );
        handle
    }
    fn invoke(&mut self, import: usize, args: &[BV]) -> BV {
        let reply = raw(&format!("callee_reply_{}", self.replies.len()));
        self.step(import, &yes(), args, &[], &reply);
        reply
    }
    fn get(&mut self, guard: &Bool, pair: &BV, index: u32, answer: &BV) {
        self.step(
            self.get_import,
            guard,
            &[pair.clone(), num(index)],
            &[],
            answer,
        );
    }
    fn violation(self, module: &Module<'_>, name: &str, inputs: &[BV], answer: BV) -> Bool {
        let (out, events) = module.scripted(name, inputs, &self.replies);
        assert_eq!(events.len(), self.expected.len());
        let mut wrong = vec![inequivalence(
            out,
            Outcome {
                word: answer,
                trap: self.live.not(),
            },
        )];
        for (e, r) in events.iter().zip(self.expected) {
            wrong.push(mismatch(e, &r.enabled, &r.args));
            for (i, item) in r.memory.iter().enumerate() {
                wrong.push(Bool::and(&[
                    r.enabled.clone(),
                    e.word_at(u64::from(self.offsets[r.memory.len()]) + 8 * i as u64)
                        .ne(item),
                ]));
            }
        }
        Bool::or(&wrong)
    }
}

// SDK try_invoke_contract returns Result<Result<T, T::Error>,
// Result<E, InvokeError>>. The outer bit distinguishes a remote error
// from a successful call with an unconvertible value. A typed conversion
// failure must supply its SDK error instead of the rejected input word.
struct Attempt {
    outer_ok: Bool,
    converted: Bool,
    outer: BV,
    inner: BV,
    raw: BV,
}
impl Attempt {
    fn new(s: &mut Script, reply: BV, accepted: Bool, known: Bool) -> Self {
        let outer_ok = low_byte(&reply, 3).not();
        let success = s.vector(&outer_ok, &[flag(accepted.clone(), 64), reply.clone()]);
        Self::with_success(s, reply, accepted, known, success)
    }
    fn alias(s: &mut Script, reply: BV) -> Self {
        // Result<T,E>::try_from_val has type Error for its own failures.
        // The outer channel already removed every remote Error. A rejected
        // success payload is a local Value/UnexpectedType, never a remote E.
        let outer_ok = low_byte(&reply, 3).not();
        let accepted = tag(&reply, 4);
        let ok = Bool::and(&[outer_ok.clone(), accepted.clone()]);
        let err = Bool::and(&[outer_ok, accepted.not()]);
        let decoded = s.vector(&ok, &[word(1), reply.clone()]);
        let rejected = s.vector(&err, &[word(0), unexpected_type()]);
        let success = accepted.ite(&decoded, &rejected);
        Self::with_success(s, reply, accepted, yes(), success)
    }
    fn with_success(s: &mut Script, reply: BV, accepted: Bool, known: Bool, success: BV) -> Self {
        let failed = low_byte(&reply, 3);
        let outer_ok = failed.not();
        let ok = s.vector(&outer_ok, &[word(1), success.clone()]);
        // These probes request Error or a declared contract enum. A
        // successful reply, an accepted Error and an unrecognized contract
        // code retain all bits. Only a noncontract fallback is Abort. Its
        // private representation is the same for every category and code.
        use stellar_xdr::{ScErrorCode, ScErrorType};
        let abort = u32v(ScErrorCode::InternalError as u32)
            .concat(u32v((ScErrorType::Context as u32) << 8 | 3));
        let preserve = Bool::or(&[outer_ok.clone(), known.clone(), tag(&reply, 3)]);
        let payload = preserve.ite(&reply, &abort);
        let failure = s.vector(&failed, &[flag(known.clone(), 64), payload.clone()]);
        let err = s.vector(&failed, &[word(0), failure.clone()]);
        Self {
            converted: outer_ok.ite(&accepted, &known),
            inner: outer_ok.ite(&success, &failure),
            outer: outer_ok.ite(&ok, &err),
            outer_ok,
            raw: payload,
        }
    }
    fn status(&self, s: &mut Script, guard: &Bool) {
        s.get(guard, &self.outer, 0, &flag(self.outer_ok.clone(), 64));
    }
    fn nested(&self, s: &mut Script, guard: &Bool) -> BV {
        // A projected vector may be assigned a new relative handle on
        // every host read. Check that the following get consumes the
        // handle from this particular projection. A direct scalar reply
        // (e.g. a compact u64 or conversion Error) keeps its bits.
        let fresh = BV::new_const(format!("projection_{}", s.replies.len()), 32).concat(u32v(75));
        let inner = tag(&self.inner, 75).ite(&fresh, &self.inner);
        s.get(guard, &self.outer, 1, &inner);
        inner
    }
    fn inspect(&self, s: &mut Script, guard: &Bool) -> BV {
        let inner = self.nested(s, guard);
        s.get(guard, &inner, 0, &flag(self.converted.clone(), 64));
        inner
    }
    // Ordinary matches with a fallback still inspect the outer flag on
    // every arm. A grouped match performs this projection only once.
    fn pattern(&self, s: &mut Script, arm: &Bool, inspect: &Bool) {
        self.status(s, arm);
        let _ = self.inspect(s, inspect);
    }
    fn binding(&self, s: &mut Script, guard: &Bool) {
        let inner = self.nested(s, guard);
        s.get(guard, &inner, 1, &self.raw);
    }
}

fn dynamic() -> ([BV; 3], Bool) {
    let args = ["target", "method", "args"].map(raw);
    let [target, method, values] = &args;
    // The Wasm adapter accepts SymbolSmall by tag and SymbolObject by
    // its full low word. The symbol itself passes through unchanged.
    let symbol = Bool::or(&[low_byte(method, 14), tag(method, 74)]);
    let valid = Bool::and(&[tag(target, 77), symbol, tag(values, 75)]);
    (args, valid)
}

#[test]
fn all_dynamic_exports_forward_the_exact_three_arguments() {
    let bytes = artifact(CROSS);
    let module = Module::with_imports(
        &bytes,
        &[("d", "_", 3), ("d", "0", 3), ("v", "1", 2), ("v", "g", 2)],
    );
    let (inputs, valid) = dynamic();
    for name in ["relay", "typed", "attempted", "classify"] {
        let mut s = Script::new(valid.clone(), 3, 2);
        let fallible = matches!(name, "attempted" | "classify");
        let result = s.invoke(usize::from(fallible), &inputs);
        let accepted = tag(&result, 4);
        let expected = if fallible {
            let a = Attempt::new(&mut s, result.clone(), accepted.clone(), yes());
            a.status(&mut s, &yes());
            if name == "attempted" {
                flag(a.outer_ok, 64)
            } else {
                let inner = a.inspect(&mut s, &a.outer_ok);
                s.get(&accepted, &inner, 1, &a.raw);
                a.outer_ok.ite(&accepted.ite(&result, &num(11)), &num(12))
            }
        } else {
            if name == "typed" {
                s.require(accepted);
            }
            result
        };
        unsat(
            &format!("client cross.{name}"),
            s.violation(&module, name, &inputs, expected),
        );
    }
}

// The memory profile uses no SDK vectors for the nested invocation
// result. Check the raw reply, selected channel, conversion, host arguments
// and liveness for every input word and both trapping and successful calls.
fn register_violation(bytes: &[u8], name: &str) -> Bool {
    let module = Module::registers(bytes, &[("d", "_", 3), ("d", "0", 3)], 2);
    let (inputs, valid) = dynamic();
    let mut s = Script::new(valid, usize::MAX, usize::MAX);
    let reply = s.invoke(1, &inputs);
    let ok = low_byte(&reply, 3).not();
    let answer = if name == "attempted" {
        flag(ok, 64)
    } else {
        ok.ite(&tag(&reply, 4).ite(&reply, &num(11)), &num(12))
    };
    s.violation(&module, name, &inputs, answer)
}

#[test]
fn local_result_registers_preserve_invocation_and_conversion_errors() {
    let bytes = memory_artifact(CROSS);
    for name in ["attempted", "classify"] {
        unsat(name, register_violation(&bytes, name));
    }
}

#[test]
fn overwriting_a_live_conversion_payload_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let mut bytes = memory_artifact(CROSS);
    let mut site = None;
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(f) = payload.unwrap() {
            for op in f.get_operators_reader().unwrap().into_iter_with_offsets() {
                let (op, at) = op.unwrap();
                if matches!(op, Operator::GlobalSet { global_index: 1 }) {
                    assert!(site.replace(at + 1).is_none());
                }
            }
        }
    }
    let at = site.unwrap();
    assert_eq!(bytes[at], 1);
    bytes[at] = 0;
    assert_eq!(
        solver_for(register_violation(&bytes, "classify")).check(),
        SatResult::Sat
    );
}

fn clients_module(bytes: &[u8]) -> Module<'_> {
    Module::with_imports(
        bytes,
        &[
            ("d", "0", 3), // try_call
            ("v", "1", 2), // vec_get
            ("x", "0", 2), // obj_cmp
            ("d", "_", 3), // call
            ("a", "0", 1), // require_auth
            ("x", "3", 0), // get_ledger_sequence
            ("l", "_", 3), // put_contract_data
            ("v", "g", 2), // vec_new_from_linear_memory
        ],
    )
}

#[test]
fn generated_client_unwraps_the_success_type_of_a_result() {
    let bytes = artifact(CLIENTS);
    let module = clients_module(&bytes);
    let [target, enabled] = ["target", "enabled"].map(raw);
    let mut s = Script::clients(Bool::and(&[tag(&target, 77), enabled.bvule(word(1))]));
    let values = s.vector(&yes(), std::slice::from_ref(&enabled));
    let result = s.invoke(3, &[target.clone(), symbol("attempt"), values]);
    s.require(tag(&result, 4));
    unsat(
        "client clients.plain",
        s.violation(&module, "plain", &[target, enabled], result),
    );
}

enum Action {
    Plain,
    Outer,
    ErrorFirst,
    Value,
    Known,
    AliasPlain,
    AliasNested,
}
fn quote(bytes: &[u8], action: Action) -> Bool {
    let inputs = ["target", "asset", "units", "cap"].map(raw);
    let [target, asset, units, cap] = &inputs;
    let valid = Bool::and(&[tag(target, 77), tag(asset, 77), tag(units, 4), tag(cap, 4)]);
    let ordinary = matches!(action, Action::Plain | Action::AliasPlain);
    let (module, mut s) = if ordinary {
        (
            Module::with_imports(bytes, &[("d", "_", 3), ("v", "g", 2)]),
            Script::new(valid, 1, 0),
        )
    } else {
        (
            Module::with_imports(bytes, &[("d", "0", 3), ("v", "1", 2), ("v", "g", 2)]),
            Script::new(valid, 2, 1),
        )
    };
    let values = s.vector(&yes(), &inputs[1..]);
    let result = s.invoke(0, &[target.clone(), symbol("quote"), values]);
    let accepted = tag(&result, 4);
    let declared = Bool::or(&[4, 35].map(|code| result.eq(error(code))));
    // For an alias the direct adapter converts the entire Result first.
    // Errors outside the declared enum fail conversion before unwrap_or.
    let answer = if matches!(action, Action::AliasPlain) {
        s.require(Bool::or(&[accepted.clone(), declared]));
        accepted.ite(&result, &num(77))
    } else if ordinary {
        s.require(accepted);
        result
    } else {
        let known = if matches!(action, Action::AliasNested) {
            yes()
        } else {
            declared
        };
        let a = if matches!(action, Action::AliasNested) {
            Attempt::alias(&mut s, result.clone())
        } else {
            Attempt::new(&mut s, result.clone(), accepted.clone(), known.clone())
        };
        if matches!(action, Action::ErrorFirst) {
            // Keep every honest status, and additionally require that a
            // malformed root response traps before selecting either arm.
            let supplied = raw("root_status");
            let correct = flag(a.outer_ok.clone(), 64);
            let observed = supplied.bvule(word(1)).ite(&correct, &supplied);
            s.get(&yes(), &a.outer, 0, &observed);
            s.require(observed.bvule(word(1)));
        } else {
            a.status(&mut s, &yes());
        }
        match action {
            Action::Outer => flag(a.outer_ok, 64),
            Action::ErrorFirst => a.outer_ok.ite(&num(81), &num(80)),
            Action::Known => {
                s.require(a.outer_ok.not());
                let _ = a.inspect(&mut s, &yes());
                flag(known, 64)
            }
            Action::Value => {
                s.require(a.outer_ok.clone());
                let inner = a.inspect(&mut s, &yes());
                s.get(&accepted, &inner, 1, &a.raw);
                accepted.ite(&result, &num(77))
            }
            Action::AliasNested => {
                // The outer result has already separated every Error word,
                // so the innermost Result can only contain a converted u32.
                s.require(a.outer_ok.clone());
                let inner = a.inspect(&mut s, &yes());
                s.require(accepted);
                s.get(&yes(), &inner, 1, &a.raw);
                result
            }
            Action::Plain | Action::AliasPlain => unreachable!(),
        }
    };
    s.violation(&module, "run", &inputs, answer)
}

#[test]
fn an_error_first_match_keeps_the_declared_polarity_and_one_status_read() {
    let original = client(
        "try_quote",
        "u32",
        "match call { Err(_) => 80, Ok(_) => 81 }",
        false,
    );
    unsat(
        "error-first client dispatch",
        quote(&original, Action::ErrorFirst),
    );
    // Exchange just the root constructors. The same invocation and
    // vector trace must give a distinguishing declared error reply.
    let mutant = client(
        "try_quote",
        "u32",
        "match call { Ok(_) => 80, Err(_) => 81 }",
        false,
    );
    let solver = solver_for(quote(&mutant, Action::ErrorFirst));
    solver.assert(raw("callee_reply_1").eq(error(4)));
    assert_eq!(solver.check(), SatResult::Sat);
}

#[test]
fn generated_quote_keeps_the_callee_symbol_vector_and_both_flags() {
    for (method, output, body, action) in [
        ("quote", "u32", "call", Action::Plain),
        ("try_quote", "bool", "call.is_ok()", Action::Outer),
        (
            "try_quote",
            "bool",
            "call.unwrap_err().is_ok()",
            Action::Known,
        ),
        (
            "try_quote",
            "u32",
            "call.unwrap().unwrap_or(77)",
            Action::Value,
        ),
    ] {
        unsat(
            &format!("client {method} {body}"),
            quote(&client(method, output, body, false), action),
        );
    }
}

#[test]
fn a_retargeted_client_keeps_the_original_address_and_calls_the_replacement() {
    let bytes = artifact(CLIENTS);
    let [from, to] = ["from", "to"].map(raw);
    let mut s = Script::clients(Bool::and(&[tag(&from, 77), tag(&to, 77)]));
    let values = s.vector(&yes(), &[word(1)]);
    let result = s.invoke(3, &[to.clone(), symbol("attempt"), values]);
    s.require(tag(&result, 4));
    let tuple = s.vector(&yes(), &[from.clone(), to.clone(), result]);
    unsat(
        "client clients.route",
        s.violation(&clients_module(&bytes), "route", &[from, to], tuple),
    );
}

fn error(n: u32) -> BV {
    u32v(n).concat(u32v(3))
}
fn unexpected_type() -> BV {
    use stellar_xdr::{ScErrorCode, ScErrorType};
    u32v(ScErrorCode::UnexpectedType as u32).concat(u32v(((ScErrorType::Value as u32) << 8) | 3))
}
fn attempt(s: &mut Script, target: &BV, enabled: &BV) -> BV {
    let args = s.vector(&yes(), std::slice::from_ref(enabled));
    s.invoke(0, &[target.clone(), symbol("attempt"), args])
}

#[test]
fn unknown_contract_errors_preserve_the_code_and_keep_aborts_separate() {
    let bytes = artifact(CLIENTS);
    let target = raw("target");
    let mut s = Script::clients(tag(&target, 77));
    let result = attempt(&mut s, &target, &word(0));
    let known = result.eq(error(7));
    let a = Attempt::new(&mut s, result.clone(), tag(&result, 4), known.clone());
    let unrecognized = Bool::and(&[a.outer_ok.not(), known.not()]);
    let contract = Bool::and(&[unrecognized.clone(), tag(&result, 3)]);
    let abort = Bool::and(&[unrecognized.clone(), contract.not()]);
    a.pattern(&mut s, &yes(), &a.outer_ok.not());
    a.binding(&mut s, &unrecognized);
    a.binding(&mut s, &contract);
    a.pattern(
        &mut s,
        &contract.not(),
        &Bool::and(&[contract.not(), a.outer_ok.not()]),
    );
    a.binding(&mut s, &abort);
    let code = result.extract(63, 32).concat(u32v(4));
    let expected = contract.ite(&code, &abort.ite(&num(41), &num(42)));
    unsat(
        "client clients.unknown",
        s.violation(&clients_module(&bytes), "unknown", &[target], expected),
    );
}

#[test]
fn wide_result_conversion_happens_only_for_a_successful_invocation() {
    let bytes = artifact(CLIENTS);
    let [target, enabled] = ["target", "enabled"].map(raw);
    let mut s = Script::clients(Bool::and(&[tag(&target, 77), enabled.bvule(word(1))]));
    let result = attempt(&mut s, &target, &enabled);
    let wide = Bool::or(&[low_byte(&result, 6), tag(&result, 64)]);
    // The inner Result<u64, Error> is one word. The Result tag test
    // needs no vector read once the outer payload has been fetched.
    let success = wide.ite(&result, &unexpected_type());
    let a = Attempt::with_success(&mut s, result, wide.clone(), yes(), success);
    let wrong_type = Bool::and(&[a.outer_ok.clone(), wide.not()]);
    a.status(&mut s, &yes());
    let _ = a.nested(&mut s, &a.outer_ok);
    let _ = a.nested(&mut s, &wrong_type);
    let _ = a.inspect(&mut s, &a.outer_ok.not());
    let _ = a.inspect(&mut s, &yes().not());
    let expected = a.outer_ok.ite(&wide.ite(&num(31), &num(32)), &num(33));
    unsat(
        "client clients.convert",
        s.violation(
            &clients_module(&bytes),
            "convert",
            &[target, enabled],
            expected,
        ),
    );
}

// Only Status::Paused converts to the clients fixture's declared error.
// A comparison here can only see two identical Error words, so the
// shallow equality path must bypass the obj_cmp import entirely.
fn paused(s: &mut Script, a: &Attempt) {
    let known = a.raw.eq(error(4));
    let _ = a.inspect(s, &a.outer_ok.not());
    a.binding(s, &known);
    s.step(2, &yes().not(), &[a.raw.clone(), error(4)], &[], &word(0));
}

#[test]
fn dynamic_try_invoke_matches_only_the_declared_contract_error() {
    let bytes = artifact(CLIENTS);
    let (inputs, valid) = dynamic();
    let mut s = Script::clients(valid);
    let result = s.invoke(0, &inputs);
    let known = result.eq(error(4));
    let a = Attempt::new(&mut s, result.clone(), tag(&result, 4), known.clone());
    a.status(&mut s, &yes());
    paused(&mut s, &a);
    unsat(
        "client clients.dynamic",
        s.violation(&clients_module(&bytes), "dynamic", &inputs, flag(known, 64)),
    );
}

#[test]
fn typed_try_method_distinguishes_all_five_outcomes() {
    let bytes = artifact(CLIENTS);
    let [target, enabled] = ["target", "enabled"].map(raw);
    let mut s = Script::clients(Bool::and(&[tag(&target, 77), enabled.bvule(word(1))]));
    let result = attempt(&mut s, &target, &enabled);
    let accepted = tag(&result, 4);
    let known = result.eq(error(4));
    let a = Attempt::new(&mut s, result.clone(), accepted.clone(), known.clone());
    let bad_value = Bool::and(&[a.outer_ok.clone(), accepted.not()]);
    let other = Bool::and(&[a.outer_ok.not(), known.not()]);
    let unknown = Bool::and(&[other.clone(), tag(&result, 3)]);
    a.status(&mut s, &yes());
    let _ = a.inspect(&mut s, &a.outer_ok);
    a.binding(&mut s, &accepted);
    let _ = a.inspect(&mut s, &bad_value);
    paused(&mut s, &a);
    let _ = a.inspect(&mut s, &other);
    a.binding(&mut s, &other);
    let _ = a.inspect(&mut s, &unknown);
    // The Contract(code) arm first tests the variant, then binds code.
    a.binding(&mut s, &unknown);
    a.binding(&mut s, &unknown);
    let code = result.extract(63, 32).concat(u32v(4));
    let success = accepted.ite(&result, &num(21));
    let failure = known.ite(&num(22), &unknown.ite(&code, &num(23)));
    let expected = a.outer_ok.ite(&success, &failure);
    unsat(
        "client clients.classify",
        s.violation(
            &clients_module(&bytes),
            "classify",
            &[target, enabled],
            expected,
        ),
    );
}

#[test]
fn a_returned_error_allows_the_followup_read_but_a_host_trap_stops_it() {
    let bytes = artifact(CLIENTS);
    let [target, enabled, fallback] = ["target", "enabled", "fallback"].map(raw);
    let valid = Bool::and(&[tag(&target, 77), enabled.bvule(word(1)), tag(&fallback, 4)]);
    let mut s = Script::clients(valid);
    let result = attempt(&mut s, &target, &enabled);
    let accepted = tag(&result, 4);
    let known = result.eq(error(4));
    let a = Attempt::new(&mut s, result.clone(), accepted.clone(), known.clone());
    a.pattern(&mut s, &yes(), &a.outer_ok);
    a.binding(&mut s, &accepted);
    a.status(&mut s, &accepted.not());
    paused(&mut s, &a);
    let args = s.vector(&yes(), std::slice::from_ref(&fallback));
    let cached = s.invoke(3, &[target.clone(), symbol("cached"), args]);
    s.require(tag(&cached, 4));
    let value = accepted.ite(&result, &known.ite(&num(0), &num(u32::MAX)));
    let tuple = s.vector(&yes(), &[value, cached]);
    unsat(
        "client clients.checkpoint",
        s.violation(
            &clients_module(&bytes),
            "checkpoint",
            &[target, enabled, fallback],
            tuple,
        ),
    );
}

#[test]
fn interchanging_two_equal_width_arguments_has_a_counterexample() {
    use wasmparser::{Operator, Parser, Payload};
    let original = client("quote", "u32", "call", false);
    let mut bytes = original.clone();
    let mut sites = Vec::new();
    for item in Parser::new(0).parse_all(&bytes) {
        let Payload::CodeSectionEntry(body) = item.unwrap() else {
            continue;
        };
        let ops = body
            .get_operators_reader()
            .unwrap()
            .into_iter_with_offsets()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        for window in ops.windows(3) {
            let [(Operator::I32Const { value: slot }, _), (Operator::LocalGet { local_index: index }, offset), (Operator::I64Store { .. }, _)] =
                window
            else {
                continue;
            };
            if matches!((*slot, *index), (8, 1) | (16, 2)) {
                sites.push(offset + 1);
            }
        }
    }
    assert_eq!(sites.len(), 2);
    // The vector keeps its length, each member its tag, and the callee
    // and method are unchanged. Only units and cap trade positions.
    bytes.swap(sites[0], sites[1]);
    let solver = solver_for(quote(&bytes, Action::Plain));
    solver.assert(Bool::new_const("host_failure_0").not());
    solver.assert(Bool::new_const("host_failure_1").not());
    solver.assert(tag(&raw("callee_reply_1"), 4));
    assert_eq!(solver.check(), SatResult::Sat);
    let model = solver.get_model().unwrap();
    let witness = |name| model.eval(&raw(name), true).unwrap().as_u64().unwrap();
    let [target, asset, units, cap] = ["target", "asset", "units", "cap"].map(witness);
    assert_eq!(
        [target, asset, units, cap].map(|v| v as u32),
        [77, 77, 4, 4]
    );
    assert_ne!(units, cap);
    let inputs = [target, asset, units, cap];
    assert_eq!(replay(&original, inputs), units);
    assert_eq!(replay(&bytes, inputs), cap);
}

// Concrete replay uses an independent Wasm engine. The test callee
// returns the second argument it actually received from guest memory.
fn replay(bytes: &[u8], inputs: [u64; 4]) -> u64 {
    use wasmi::{Caller, Engine, Linker, Store};

    const HANDLE: i64 = (1 << 32) | 75;
    let engine = Engine::default();
    let module = wasmi::Module::new(&engine, bytes).unwrap();
    let mut linker = Linker::new(&engine);
    linker
        .func_wrap(
            "v",
            "g",
            |mut caller: Caller<'_, [u64; 3]>, pos: i64, len: i64| {
                assert_eq!((pos, len), (4, (3 << 32) | 4));
                let memory = caller.get_export("memory").unwrap().into_memory().unwrap();
                let mut contents = [0u8; 24];
                memory.read(&caller, 0, &mut contents).unwrap();
                for (out, chunk) in caller.data_mut().iter_mut().zip(contents.chunks_exact(8)) {
                    *out = u64::from_le_bytes(chunk.try_into().unwrap());
                }
                HANDLE
            },
        )
        .unwrap();
    let selector = symbol("quote").as_u64().unwrap();
    linker
        .func_wrap(
            "d",
            "_",
            move |caller: Caller<'_, [u64; 3]>, target: i64, method: i64, args: i64| {
                assert_eq!(
                    (target as u64, method as u64, args),
                    (inputs[0], selector, HANDLE)
                );
                assert_eq!(caller.data()[0], inputs[1]);
                caller.data()[1] as i64
            },
        )
        .unwrap();
    let mut store = Store::new(&engine, [0u64; 3]);
    let instance = linker.instantiate_and_start(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(i64, i64, i64, i64), i64>(&store, "run")
        .unwrap();
    let [target, asset, units, cap] = inputs.map(|x| x as i64);
    run.call(&mut store, (target, asset, units, cap)).unwrap() as u64
}

#[test]
fn client_fields_preserve_authentication_and_temporary_address_evaluation() {
    let bytes = artifact(CLIENTS);
    let module = clients_module(&bytes);
    let target = raw("target");
    let sequence = BV::new_const("ledger_sequence", 32).concat(u32v(4));
    let mut s = Script::clients(tag(&target, 77));
    s.step(4, &yes(), std::slice::from_ref(&target), &[], &word(2));
    s.step(5, &yes(), &[], &[], &sequence);
    s.step(
        6,
        &yes(),
        &[target.clone(), sequence.clone(), word(2)],
        &[],
        &word(2),
    );
    unsat(
        "client clients.remember",
        s.violation(
            &module,
            "remember",
            std::slice::from_ref(&target),
            sequence.clone(),
        ),
    );
    let mut s = Script::clients(tag(&target, 77));
    s.step(5, &yes(), &[], &[], &sequence);
    let tuple = s.vector(&yes(), &[sequence, target.clone(), num(2)]);
    unsat(
        "client clients.inline",
        s.violation(&module, "inline", &[target], tuple),
    );
}

#[test]
fn nested_option_in_the_client_guest_distinguishes_both_booleans_from_none() {
    let bytes = artifact(CLIENTS);
    let option = raw("optional_bool");
    let expected = option
        .eq(word(2))
        .ite(&num(3), &option.eq(word(1)).ite(&num(1), &num(2)));
    let actual = clients_module(&bytes).run("nested", std::slice::from_ref(&option));
    unsat(
        "client clients.nested",
        inequivalence(
            actual,
            Outcome {
                word: expected,
                trap: option.bvugt(word(2)),
            },
        ),
    );
}

// The SDK macro strips an explicit Result<T, E> return syntactically.
// An alias to that Result instead stays in the successful value position,
// so every returned Error enters the generic SDK Error branch.
#[test]
fn an_alias_preserves_the_full_inner_type_and_generic_invocation_error() {
    for (method, body, action) in [
        ("quote", "call.unwrap_or(77)", Action::AliasPlain),
        (
            "try_quote",
            "call.unwrap().unwrap().unwrap_or(77)",
            Action::AliasNested,
        ),
    ] {
        unsat(
            &format!("client alias {method} {body}"),
            quote(&client(method, "u32", body, true), action),
        );
    }
    let bytes = artifact(CLIENTS);
    let module = clients_module(&bytes);
    let target = raw("target");
    let mut s = Script::clients(tag(&target, 77));
    let result = attempt(&mut s, &target, &word(0));
    let a = Attempt::alias(&mut s, result.clone());
    let failed = low_byte(&result, 3);
    a.pattern(&mut s, &yes(), &failed);
    unsat(
        "client clients.alias_status",
        s.violation(
            &module,
            "alias_status",
            std::slice::from_ref(&target),
            flag(failed, 64),
        ),
    );
}
