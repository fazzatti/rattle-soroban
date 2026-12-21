use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

#[test]
fn reserved_account_implementations_need_the_sdk_attribute() {
    let err = error("impl CustomAccountInterface for Test {}");
    assert!(err.contains("use #[contractimpl]"), "{err}");
}

#[test]
fn the_sdk_authorization_namespace_recognizes_constructor_contexts() {
    compile_unverified(&contract("use soroban_sdk::auth::{ContractExecutable,ContractExecutableRef,CreateContractHostFnContext,CreateContractWithConstructorHostFnContext};
    #[contractimpl] impl Test { pub fn f(c:CreateContractWithConstructorHostFnContext){let _=c;} }")).unwrap();
}

#[test]
fn unsupported_authorization_imports_are_rejected() {
    let err = error("use soroban_sdk::auth::*; #[contractimpl] impl Test {pub fn f(){}}");
    assert!(err.contains("expected a function"), "{err}");
}

#[test]
fn unsupported_crypto_imports_are_rejected() {
    let err = error("use soroban_sdk::crypto::*; #[contractimpl] impl Test {pub fn f(){}}");
    assert!(err.contains("expected a function"), "{err}");
}

#[test]
fn an_associated_signature_type_cannot_be_generic() {
    let err =
        error("#[contractimpl] impl CustomAccountInterface for Test {type Signature<T> = T;}");
    assert!(err.contains("concrete Signature"), "{err}");
}

#[test]
fn duplicate_associated_types_are_rejected() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Signature=();}");
    assert!(err.contains("once each"), "{err}");
}

#[test]
fn an_account_requires_both_associated_types() {
    let err = error("#[contractimpl] impl CustomAccountInterface for Test {type Error=Error;}");
    assert!(err.contains("requires Signature and Error"), "{err}");
}

#[test]
fn an_ordinary_method_cannot_implement_the_reserved_trait() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn run(){}}");
    assert!(err.contains("single fn __check_auth"), "{err}");
}

#[test]
fn authentication_cannot_omit_the_context_vector() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature){}}");
    assert!(err.contains("expects Env, Hash<32>"), "{err}");
}

#[test]
fn a_bytes_argument_cannot_stand_in_for_the_trusted_hash() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:BytesN<32>,s:Self::Signature,c:Vec<Context>){}}");
    assert!(err.contains("argument types"), "{err}");
}

#[test]
fn authentication_requires_an_explicit_result() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Error;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>){}}");
    assert!(err.contains("must return Result"), "{err}");
}

#[test]
fn authentication_cannot_substitute_its_error_type() {
    let err=error("#[contractimpl] impl CustomAccountInterface for Test {type Signature=();type Error=Denied;fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>)->Result<(),Other>{}}");
    assert!(err.contains("declared Error"), "{err}");
}

#[test]
fn only_the_real_account_payload_preserves_hash_provenance() {
    compile_unverified(&contract("use soroban_sdk::{auth::{CustomAccountInterface,Context},crypto::Hash};
        #[contractimpl] impl CustomAccountInterface for Test {
            type Signature=BytesN<64>;
            type Error=Error;
            fn __check_auth(e:Env,h:Hash<32>,s:Self::Signature,c:Vec<Context>)->Result<(),Self::Error>{
                let _:BytesN<32>=h.to_bytes();
                let _=e.crypto().secp256k1_recover(&h,&s,0);
                Ok(())
            }
        }")).unwrap();
}

#[test]
fn a_function_like_associated_constant_needs_a_numeric_receiver() {
    let err = error("#[contractimpl] impl Test {pub fn f()->u32 {Bytes::BITS}}");
    assert!(err.contains("Bytes::BITS"), "{err}");
}

#[test]
fn nonliteral_doc_attributes_are_not_used_as_executable_input() {
    model(
        r#"#[contractimpl] impl Test {#[doc(hidden)] #[doc=concat!("skip")] pub fn f()->u32 reads { } {1}}"#,
    );
}
