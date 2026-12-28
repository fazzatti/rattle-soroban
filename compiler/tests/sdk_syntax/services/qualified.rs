use crate::{contract, error, model, rejected};
use rattle_soroban::compile_unverified;
mod matrix;

// Exercise a real lowering, not equality between two erased calls. The
// receiver mutant keeps the method name, arity and reference mode intact.
pub(super) fn compare(
    source: impl Fn(&str) -> String,
    dot: &str,
    qualified: &str,
    wrong: &str,
) -> Result<(), String> {
    let compile = |expr: &str| {
        compile_unverified(&contract(&source(expr)))
            .map(|out| out.wasm)
            .map_err(|err| format!("{expr} failed: {err}"))
    };
    let original = compile(dot)?;
    if original != compile(qualified)? {
        return Err("dot and qualified calls emitted different Wasm".to_owned());
    }
    if original == compile("()")? {
        return Err("deleting the call did not change emitted Wasm".to_owned());
    }
    if compile(wrong).is_ok() {
        return Err(format!("wrong receiver was accepted: {wrong}"));
    }
    Ok(())
}

#[test]
fn a_borrowed_environment_survives_helpers_closures_and_qualified_calls() {
    let body = r#"
        fn ledger(e:&Env) -> u32 { Env::ledger(e).sequence() }
        #[contractimpl] impl Test {
            pub fn who(e:&Env) -> (Address,u32)
                ensures { result.0 == e.current_contract_address() && result.1 == e.ledger().sequence() }
            {
                let read = || <Env>::current_contract_address(e);
                let here = read();
                assert!(here == Env::current_contract_address(&Default::default()));
                (here, ledger(e))
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("result.1 ==", "result.1 !=")).contains("ensures"));
}

#[test]
fn qualified_invocations_preserve_both_error_branches() {
    let body = r#"
        #[contractimpl] impl Test {
            pub fn forward(e:Env, to:Address, method:Symbol, args:Vec<Val>) -> u32
                calls { e.invoke_contract::<u32>(&to,&method,args) }
                ensures { result == response(0) }
            {
                Env::invoke_contract::<u32>(&e,&to,&method,args)
            }
            pub fn classify(e:&Env, to:Address, method:Symbol, args:Vec<Val>) -> u32
                calls { e.try_invoke_contract::<u32, Error>(&to,&method,args) }
            {
                match Env::try_invoke_contract::<u32,Error>(e,&to,&method,args) {
                    Ok(Ok(n)) => n,
                    Ok(Err(_)) => 11,
                    Err(_) => 12,
                }
            }
        }"#;
    model(body);
    assert!(rejected(&body.replace("result ==", "result !=")).contains("ensures"));
}

#[test]
fn older_aliases_preserve_release_argument_effects_and_typed_panics() {
    let code = r#"
        #[contractimpl] impl Test {
            pub fn label(e:&Env, id:u32, ok:bool) -> (String,String,u32)
                requires { ok }
                traps_if { !ok }
                ensures { result.2 == id.wrapping_add(1) }
            {
                let mut read = id;
                Env::logger(e).add("label", &[{read=read.wrapping_add(1);read}.into_val(e)]);
                if !ok { Env::panic_with_error(e, Error::from_contract_error(id)); }
                let name = "name";
                (String::from_slice(e, name), String::from_slice(e,"literal"), read)
            }
        }"#;
    model(code);
    assert!(rejected(&code.replace("result.2 ==", "result.2 !=")).contains("ensures"));
}

#[test]
fn qualified_services_require_the_right_type_and_borrow() {
    for (input, diagnostic) in [
        ("Env::current_contract_address(e)", "borrow the Env"),
        (
            "Env::current_contract_address(&e.ledger())",
            "Env service receiver",
        ),
        ("String::from_slice(e, \"name\")", "borrow the Env"),
        (
            "String::from_slice(&e, String::from_str(&e,\"x\"))",
            "expects &str",
        ),
        ("String::from_slice(\"x\")", "expects 2 arguments"),
        ("let (clock,): Ledger=e.ledger()", "matching Ledger"),
    ] {
        let body = format!("use soroban_sdk::ledger::Ledger; #[contractimpl] impl Test {{ pub fn fail(e:Env) {{ {input}; }} }}");
        let message = error(&body);
        assert!(message.contains(diagnostic), "{input}: {message}");
    }
}

#[test]
fn authorization_can_use_the_qualified_environment_receiver() {
    let source = contract(
        r#"use soroban_sdk::auth::InvokerContractAuthEntry;
        #[contractimpl] impl Test {
            pub fn permit(e:Env, entries:Vec<InvokerContractAuthEntry>) {
                Env::authorize_as_current_contract(&e,entries);
            }
        }"#,
    );
    compile_unverified(&source).unwrap();
}

#[test]
fn qualified_environment_of_a_service_is_already_borrowed() {
    model(
        r#"use soroban_sdk::prng::Prng;
        #[contractimpl] impl Test {
            pub fn sequence(e:Env) -> u32
                ensures { result == e.ledger().sequence() }
            {
                Env::ledger(Prng::env(&e.prng())).sequence()
            }
        }"#,
    );
}
