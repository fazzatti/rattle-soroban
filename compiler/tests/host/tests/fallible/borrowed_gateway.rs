use soroban_sdk::{contract, contractclient, contractimpl, Address, Env};

#[contractclient(name = "Archive")]
pub trait Write {
    fn put(e: Env, label: &str, data: &[u8]) -> u32;
}

#[contract]
pub struct BorrowedGateway;

#[contractimpl]
impl BorrowedGateway {
    pub fn send(e: Env, to: Address) -> u32 {
        Archive::new(&e, &to).put("abc", b"123")
    }

    pub fn window(e: Env, to: Address, key: u32) -> u32 {
        let data = key.to_be_bytes();
        let bytes = &data[1..3];
        let label = &"xé✓y"[1..6];
        let archive = Archive::new(&e, &to);
        Archive::try_put(&archive, label, bytes).unwrap().unwrap()
    }

    pub fn empty(e: Env, to: Address) -> u32 {
        let data = [9u8, 2];
        Archive::new(&e, &to).put("", &data[1..1])
    }
}
