//! Keep the exact salt domain through generic helper specialization.
use crate::{diagnostic, model, proof_error};

#[test]
fn an_owned_deployment_wrapper_is_evaluated_once_across_the_generic_call() {
    let source = r#"
        use soroban_sdk::deploy::{Deployer,DeployerWithAddress};
        struct Salt(BytesN<32>);
        impl IntoVal<Env,BytesN<32>> for Salt {
            fn into_val(&self,_:&Env)->BytesN<32>{self.0.clone()}
        }
        fn predicted<S:IntoVal<Env,BytesN<32>>>(e:&Env,salt:S)->Address{
            let target=Deployer::with_current_contract(&e.deployer(),salt);
            DeployerWithAddress::deployed_address(&target)
        }
        #[contract] pub struct Factory;
        #[contractimpl] impl Factory {
            pub fn predict(e:Env,s:BytesN<32>)->(Address,u32)
                uses { get_contract_id }
                ensures { result.1==1 }
            {
                let mut visits=0u32;
                let id=predicted(&e,{visits+=1; Salt(s)});
                (id,visits)
            }
        }"#;
    model(source);
    assert!(proof_error(&source.replace("visits+=1", "visits+=2")).contains("ensures"));
    let bad = source.replace("S:IntoVal<Env,BytesN<32>>", "S:IntoVal<Env,BytesN<31>>");
    let error = diagnostic(&bad);
    assert!(error.contains("does not implement"), "{error}");
}
