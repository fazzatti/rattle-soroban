pub(super) const SIGNED: &str = r#"
use soroban_sdk::{auth::{CustomAccountInterface, Context},crypto::Hash};
#[contracttype] pub struct Credential { pub key: BytesN<32>, pub sig: BytesN<64> }
#[contracttype] enum Key { Member(BytesN<32>), Count, Cap(Address) }
#[contracterror] #[repr(u32)] pub enum Denied { Empty=11, Unordered=20, Unknown=8, Policy=6 }
#[contractimpl]
impl Test {
    pub fn __constructor(e:Env, member:BytesN<32>) modifies {instance[Key::Member(member)], instance[Key::Count]} {
        e.storage().instance().set(&Key::Member(member),&());
        e.storage().instance().set(&Key::Count,&1u32);
    }
}
#[contractimpl]
impl CustomAccountInterface for Test {
    type Signature = Vec<Credential>;
    type Error=Denied;
    fn __check_auth(e:Env, digest:Hash<32>, signatures:Self::Signature, contexts:Vec<Context>) -> Result<(),Self::Error>
        // rules
    {
        authenticate(&e,&digest,&signatures)?;
        // apply
        Ok(())
    }
}
fn authenticate(e:&Env, digest:&Hash<32>, signatures:&Vec<Credential>)->Result<(),Denied>{
    if signatures.is_empty(){return Err(Denied::Empty);}
    for i in 0..signatures.len() {
        let current=signatures.get_unchecked(i);
        if i>0 {
            let previous=signatures.get_unchecked(i-1);
            if previous.key >= current.key {return Err(Denied::Unordered);}
        }
        if !e.storage().instance().has(&Key::Member(current.key.clone())) {
            return Err(Denied::Unknown);
        }
        e.crypto().ed25519_verify(&current.key, &digest.clone().into(), &current.sig);
    }
    Ok(())
}
"#;

const RULES: &str = r#"
    reads {}
    traps_if { signatures.is_empty() }
    reads { for i in 0..signatures.len() { instance[Key::Member(signatures.get_unchecked(i).key)] } }
    ensures { for i in 0..signatures.len() { instance[Key::Member(signatures.get_unchecked(i).key)].is_some() } }
    ensures { for i in 0..signatures.len() {
        if i == 0 { true } else { signatures.get_unchecked(i-1).key < signatures.get_unchecked(i).key }
    } }
    validates { for i in 0..signatures.len() {
        e.crypto().ed25519_verify(&signatures.get_unchecked(i).key,&digest.clone().into(),&signatures.get_unchecked(i).sig)
    } }
"#;

pub(super) fn checked() -> String {
    SIGNED.replace("// rules", RULES)
}

pub(super) const APPLY: &str = r#"
        let n=e.storage().instance().get::<_,u32>(&Key::Count).unwrap();
        let full=n==signatures.len();
        let own=e.current_contract_address();
        let mut remaining=Map::<Address,i128>::new(&e);
        for context in contexts.iter() {
            authorize(&e,&context,&own,full,&mut remaining)?;
        }
"#;

pub(super) const POLICY: &str = r#"
fn authorize(e:&Env, context:&Context, own:&Address, full:bool, remaining:&mut Map<Address,i128>)->Result<(),Denied>{
    if full {return Ok(());}
    let c=match context {
        Context::Contract(item)=>{
            if &item.contract==own {return Err(Denied::Policy);}
            item
        }
        _=>return Err(Denied::Policy),
    };
    if c.fn_name!=symbol_short!("burn") {return Ok(());}
    let available=if let Some(balance)=remaining.get(c.contract.clone()) {
        Some(balance)
    } else if let Some(cap)=e.storage().instance().get::<_,i128>(&Key::Cap(c.contract.clone())){
        Some(cap)
    }else{None};
    if let Some(left)=available {
        let spent:i128=c.args.get(1).unwrap().try_into_val(e).unwrap();
        if spent<0 || spent>left {return Err(Denied::Policy);}
        remaining.set(c.contract,left-spent);
    }
    Ok(())
}
"#;

// A mutant can read a different key and skip the argument check entirely.
// A missing burn amount must falsify the policy on such a successful path.
// Keep the postcondition defined even for a short argument vector.
const RULE: &str = r#"
    reads { for (j, previous, updated, token) in 0..contexts.len() {
        instance[Key::Count];
        instance[Key::Cap(if let Context::Contract(c) = contexts.get_unchecked(j) { c.contract } else { e.current_contract_address() })]
    } }
    ensures { for (j, previous, updated, token) in 0..contexts.len() {
        if signatures.len() == instance[Key::Count].unwrap() {
            previous.get(token) == updated.get(token)
        } else if let Context::Contract(c) = contexts.get_unchecked(j) {
            c.contract != e.current_contract_address() && if c.fn_name == symbol_short!("burn") {
                if let Some(left) = if let Some(left) = previous.get(c.contract) {
                    Some(left)
                } else {
                    instance[Key::Cap(c.contract)]
                } {
                    c.args.len() > 1 && if let Ok(amount) = i128::try_from_val(&e, &c.args.get_unchecked(1)) {
                        amount >= 0 && amount <= left && if c.contract == token {
                            updated.get(token) == Some(left - amount)
                        } else {
                            updated.get(token) == previous.get(token)
                        }
                    } else { false }
                } else {
                    updated.get(token) == previous.get(token)
                }
            } else {
                updated.get(token) == previous.get(token)
            }
        } else {
            false
        }
    } }
"#;

pub(super) fn limits() -> String {
    let rules = RULES.replace("reads {}", "reads { instance[Key::Count] }") + RULE;
    SIGNED
        .replace("// rules", &rules)
        .replace("// apply", APPLY)
        + POLICY
}
