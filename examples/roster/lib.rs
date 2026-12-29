#![cfg_attr(not(test), no_std)]
//! Look up a ticket in an ordered guest list and identify the exact list
//! used at check-in. The caller supplies the roster in ascending order.
use core::borrow::Borrow;
use soroban_sdk::{contract, contractimpl, xdr::ToXdr, BytesN, Env, IntoVal, Vec};

struct Ticket(u32);

impl Borrow<u32> for Ticket {
    fn borrow(&self) -> &u32 {
        assert!(self.0 != 0);
        &self.0
    }
}

fn member<K: Borrow<u32>>(rows: &Vec<u32>, key: K) -> bool {
    rows.contains(key)
}

fn pack<A: IntoVal<Env, BytesN<N>>, const N: usize>(e: &Env, key: A) -> BytesN<N> {
    key.into_val(e)
}

#[contract]
pub struct Roster;

#[contractimpl]
impl Roster {
    // Search operations agree on membership, but handle duplicates differently.
    pub fn locate(rows: Vec<u32>, id: u32) -> (bool, Option<u32>, Option<u32>, bool, u32, u32) {
        let hit = member(&rows, Ticket(id));
        let first = rows.first_index_of(Ticket(id));
        let mut reads = 0u32;
        let last = rows.last_index_of({
            reads += 1;
            Ticket(id)
        });
        let (found, position) = match rows.binary_search(Ticket(id)) {
            Ok(i) => (true, i),
            Err(i) => (false, i),
        };
        (hit, first, last, found, position, reads)
    }

    // Equal sets in different orders have different serialized lists.
    pub fn fingerprint(e: Env, rows: Vec<u32>) -> BytesN<32> {
        let bytes = rows.to_xdr(&e);
        let digest = e.crypto().sha256(&bytes);
        pack::<_, 32>(&e, digest)
    }

    // The same helper also accepts a token already in SDK wire format.
    pub fn typed(e: Env, src: BytesN<32>) -> BytesN<32> {
        pack::<BytesN<32>, 32>(&e, src)
    }
}
