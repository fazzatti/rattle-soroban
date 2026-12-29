use soroban_sdk::{contract, contractimpl, Env, Error, IntoVal, Map, Val, Vec};

type Entry = Option<Result<Val, Error>>;
type Reply = Result<Option<Val>, Error>;

#[contract]
pub struct Inputs;

#[contractimpl]
impl Inputs {
    pub fn encode(e: Env, raw: Val, n: u32) -> (Val, Val, Val, Val, u32) {
        let mut calls = 0u32;
        let a = Vec::<Entry>::from_array(
            &e,
            [{
                calls += 1;
                Some(Ok(raw))
            }; 2],
        );
        let b = Vec::<Reply>::from_slice(
            &e,
            &[{
                calls += 10;
                Ok(Some(raw))
            }; 2],
        );
        let data: [Entry; 2] = [{
            calls += 100;
            Some(Ok(raw))
        }; 2];
        let c = Vec::<Entry>::from_iter::<[Entry; 2]>(&e, data);
        let m = Map::<u32, Reply>::from_array(
            &e,
            [(7, {
                calls += 1000;
                Ok(Some(raw))
            }); 2],
        );
        let value: [Reply; 2] = [Ok(Some(raw)), Ok(None)];
        let view: &[Reply] = &value[..n as usize];
        let mut d = Vec::<Reply>::from_slice(&e, view);
        d.extend_from_slice(view);
        (
            a.to_val(),
            b.to_val(),
            c.to_val(),
            (m.to_val(), d.to_val()).into_val(&e),
            calls,
        )
    }
}
