//! Constrain the source type before erasure to Val. Compare complete
//! emitted modules so annotations cannot introduce a second evaluation.
use crate::{contract, error, model};
use rattle_soroban::compile_unverified;

fn fixture(stmt: &str) -> String {
    format!(
        r#"
    use soroban_sdk::{{deploy::DeployerWithAddress, events::Events}};
    #[contractevent] pub struct Set {{pub n:u32}}
    #[contractevent] pub struct Reset {{pub n:u32}}
    #[contracterror] #[derive(Copy,Clone,Debug)] #[repr(u32)] pub enum Stop {{ No=1 }}
    type Pair=(u32,bool);
    type Empty=();
    #[contractimpl] impl Test {{
      pub fn apply(e:Env, salt:BytesN<32>, hash:BytesN<32>, n:u32, xs:Vec<u32>, x:Val) {{
        {stmt};
      }}
    }}"#
    )
}

#[test]
fn inputs_receive_type_hints_before_the_host_conversion() {
    let compile = |s: &str| {
        compile_unverified(&contract(&fixture(s)))
            .unwrap_or_else(|e| panic!("{s}: {e}"))
            .wasm
    };
    for (typed, inferred) in [
        ("Events::publish::<(u32,_),u64>(&e.events(),(1,true),2)","e.events().publish((1u32,true),2u64)"),
        (r#"let b:&[u8]=b"tag";e.events().publish::<(),&[u8]>((),b)"#,r#"let b:&[u8]=b"tag";e.events().publish((),b)"#),
        ("e.events().publish::<Pair,_>((3,true),n)","e.events().publish((3u32,true),n)"),
        (r#"e.events().publish::<(&str,),&str>(("id",),"txt")"#, r#"e.events().publish(("id",),"txt")"#),
        ("e.events().publish::<Empty,Val>((),x)","e.events().publish((),x)"),
        ("e.events().publish::<(),&Val>((),&x)","e.events().publish((),&x)"),
        ("e.events().publish::<(),&_>((),&x)","e.events().publish((),&x)"),
        ("e.events().publish::<Vec<u32>,_>(xs,true)","e.events().publish(xs,true)"),
        ("let topics=(n,true);e.events().publish::<Pair,bool>(topics,true)","let topics=(n,true);e.events().publish(topics,true)"),
        ("Events::publish_event::<Set>(&e.events(),&Set{n})","e.events().publish_event(&Set{n})"),
        ("e.events().publish_event::<_>(&Set{n})","e.events().publish_event(&Set{n})"),
        ("Env::panic_with_error::<Stop>(&e,Stop::No)","e.panic_with_error(Stop::No)"),
        ("e.panic_with_error::<Error>(Error::from_contract_error(n))","e.panic_with_error(Error::from_contract_error(n))"),
        ("e.deployer().with_current_contract(salt).deploy_v2::<(u32,bool)>(hash,(2,true))","e.deployer().with_current_contract(salt).deploy_v2(hash,(2u32,true))"),
        ("DeployerWithAddress::deploy_contract::<Vec<u32>>(&e.deployer().with_current_contract(salt),ContractExecutable::Wasm(hash),xs)","e.deployer().with_current_contract(salt).deploy_contract(ContractExecutable::Wasm(hash),xs)"),
        ("let d=e.deployer().with_current_contract(salt);d.deploy_contract::<()>(ContractExecutable::Wasm(hash),())","let d=e.deployer().with_current_contract(salt);d.deploy_contract(ContractExecutable::Wasm(hash),())"),
    ]{
        assert_eq!(compile(typed),compile(inferred),"{typed}");
    }
}

#[test]
fn annotations_do_not_reorder_effects_or_erase_the_publish_clause() {
    model(
        r#"#[contractimpl] impl Test {
      pub fn sample(e:Env)->u32
        emits { e.events().publish((1u32,2u32),3u32) }
        ensures {result==3}
      {
        let mut n=0u32;
        e.events().publish::<(u32,u32),u32>(
           ({n+=1; n},{n+=1; n}),{n+=1; n});
        n
      }
    }"#,
    );
}

#[test]
fn reject_incorrect_explicit_sdk_signatures() {
    for (stmt,expected) in [
        ("e.events().publish::<()>((),1)","expects 2 type"),
        ("e.events().publish::<(),3>((),1)","expects type arguments"),
        ("e.events().publish::<(u32,),bool>((n,true),true)","tuple length"),
        ("e.events().publish::<Pair,bool>((n,),true)","tuple length"),
        ("e.events().publish::<(u64,),_>((n,),n)","SDK type argument"),
        ("e.events().publish::<(),Val>((),n)","SDK type argument"),
        ("e.events().publish::<(),&Val>((),x)","reference depth"),
        ("e.events().publish::<(),Val>((),&x)","reference depth"),
        ("e.events().publish::<(),&mut Val>((),&x)","shared SDK"),
        ("e.events().publish::<(),&str>((),n)","expected a local str"),
        ("e.events().publish_event::<Set>(Set{n})","borrow the Set"),
        ("e.events().publish_event::<Reset>(&Set{n})","expected event Reset"),
        ("e.events().publish_event::<&Set>(&Set{n})","concrete event type"),
        ("e.events().publish_event::<Set<'_>>(&Set{n})","lifetime arguments"),
        ("e.panic_with_error::<Error>(Stop::No)","panic_with_error type"),
        ("e.panic_with_error::<Stop>(Error::from_contract_error(n))","SDK type argument"),
        ("e.deployer().with_current_contract(salt).deploy_v2::<(u64,)>(hash,(n,))","SDK type argument"),
        ("e.deployer().with_current_contract(salt).deploy_contract::<Vec<Val>>(ContractExecutable::Wasm(hash),xs)","SDK type argument"),
        ("DeployerWithAddress::deployed_address::<()>(&e.deployer().with_current_contract(salt))","takes no SDK type"),
    ]{
        let message=error(&fixture(stmt));
        assert!(message.contains(expected),"{stmt}: {message}");
    }
}
