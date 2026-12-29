#![no_std]

// None of the private records has a contract type, spec or Val conversion.
use soroban_sdk::{
    contract, contractimpl,
    events::Events,
    symbol_short, vec,
    xdr::{FromXdr, ToXdr},
    Bytes, Env, Event, IntoVal, SpecShakingMarker, Val, Vec,
};

#[derive(Clone, Copy)]
struct Badge(u32);
struct Alternate(u32);
struct Preview(u32);

// This encoding is deliberately not an ScVal. It must also decode invalid
// input without invoking the host's generic ScVal deserializer.
impl ToXdr for Badge {
    fn to_xdr(self, env: &Env) -> Bytes {
        let data = self.0.to_be_bytes();
        Bytes::from_array(env, &[0xb1u8, data[0], data[1], data[2], data[3]])
    }
}

impl FromXdr for Badge {
    type Error = u32;

    fn from_xdr(_env: &Env, b: &Bytes) -> Result<Self, Self::Error> {
        if b.len() != 5 {
            return Err(1);
        }
        if b.get_unchecked(0) != 0xb1u8 {
            return Err(2);
        }
        let data = [
            b.get_unchecked(1),
            b.get_unchecked(2),
            b.get_unchecked(3),
            b.get_unchecked(4),
        ];
        Ok(Self(u32::from_be_bytes(data)))
    }
}

impl SpecShakingMarker for Badge {
    fn spec_shaking_marker() {
        let env = Env::default();
        env.storage().instance().set(&1u32, &7u32);
    }
}

impl Event for Badge {
    fn topics(&self, env: &Env) -> Vec<Val> {
        let s = env.storage().instance();
        let prior = s.get::<_, u32>(&1u32).unwrap();
        s.set(&1u32, &(prior + 1));
        vec![
            env,
            symbol_short!("badge").into_val(env),
            self.0.into_val(env),
            prior.into_val(env),
        ]
    }

    fn data(&self, env: &Env) -> Val {
        let stamp = env.storage().instance().get::<_, u32>(&1u32).unwrap();
        (self.0, stamp).into_val(env)
    }
}

impl SpecShakingMarker for Alternate {}

impl Event for Alternate {
    fn topics(&self, env: &Env) -> Vec<Val> {
        vec![env, symbol_short!("alt").into_val(env)]
    }

    fn data(&self, env: &Env) -> Val {
        self.0.into_val(env)
    }

    fn publish(&self, env: &Env) {
        Badge(self.0.wrapping_add(1)).publish(env);
    }
}

// Event by itself does not require SpecShakingMarker. Only publishing does.
impl Event for Preview {
    fn topics(&self, env: &Env) -> Vec<Val> {
        Event::topics(&Badge(self.0), env)
    }

    fn data(&self, env: &Env) -> Val {
        <Badge as Event>::data(&Badge(self.0), env)
    }
}

fn visit(n: u32, visits: &mut u32) -> Badge {
    *visits += 1;
    Badge(n)
}

#[contract]
pub struct Extensions;

#[contractimpl]
impl Extensions {
    pub fn encode(e: Env, n: u32, mode: u32) -> Bytes {
        let v = Badge(n);
        match mode {
            0 => v.to_xdr(&e),
            1 => ToXdr::to_xdr(v, &e),
            2 => <Badge as ToXdr>::to_xdr(v, &e),
            3 => Badge::to_xdr(v, &e),
            _ => {
                let borrowed = &v;
                borrowed.to_xdr(&e)
            }
        }
    }

    pub fn decode(e: Env, b: Bytes, mode: u32) -> (bool, u32) {
        let item: Result<Badge, u32> = match mode {
            0 => Badge::from_xdr(&e, &b),
            1 => FromXdr::from_xdr(&e, &b),
            _ => <Badge as FromXdr>::from_xdr(&e, &b),
        };
        match item {
            Ok(v) => (true, v.0),
            Err(code) => (false, code),
        }
    }

    pub fn issue(e: Env, n: u32, mode: u32) -> (u32, u32) {
        let s = e.storage().instance();
        s.set(&1u32, &0u32);
        let mut visits = 0u32;
        match mode {
            0 => visit(n, &mut visits).publish(&e),
            1 => e.events().publish_event(&visit(n, &mut visits)),
            2 => Event::publish(&visit(n, &mut visits), &e),
            3 => <Badge as Event>::publish(&visit(n, &mut visits), &e),
            4 => Badge::publish(&visit(n, &mut visits), &e),
            5 => Alternate(visit(n, &mut visits).0).publish(&e),
            6 => Events::publish_event(&e.events(), &Alternate(visit(n, &mut visits).0)),
            _ => e.events().publish_event::<Badge>(&visit(n, &mut visits)),
        }
        (s.get::<_, u32>(&1u32).unwrap(), visits)
    }

    pub fn parts(e: Env, n: u32) -> (Vec<Val>, Val) {
        e.storage().instance().set(&1u32, &0u32);
        let event = Preview(n);
        (event.topics(&e), Preview::data(&event, &e))
    }
}
