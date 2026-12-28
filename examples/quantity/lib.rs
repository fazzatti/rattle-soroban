#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, ConversionError, Env, FromVal, IntoVal, Map, TryFromVal,
    TryIntoVal, Val, Vec,
};

const STOCK: u32 = 1;
const LAST_READ: u32 = 2;
const CAPACITY: u32 = 10_000;

// The wire format stays a plain u32. An old entry can have the right
// tag and still exceed the capacity of this stock room.
#[derive(Clone)]
struct Quantity(u32);

impl TryFromVal<Env, Val> for Quantity {
    type Error = ConversionError;

    fn try_from_val(e: &Env, raw: &Val) -> Result<Self, Self::Error> {
        match u32::try_from_val(e, raw) {
            Ok(n) if n <= CAPACITY => Ok(Self(n)),
            _ => Err(ConversionError),
        }
    }
}

impl TryFromVal<Env, Quantity> for Val {
    type Error = ConversionError;

    fn try_from_val(e: &Env, quantity: &Quantity) -> Result<Self, Self::Error> {
        if quantity.0 > CAPACITY {
            return Err(ConversionError);
        }
        Ok(quantity.0.into_val(e))
    }
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
enum AllocationError {
    Unavailable = 7,
}

type Allocation = Result<Quantity, AllocationError>;

#[contract]
pub struct StockRoom;

#[contractimpl]
impl StockRoom {
    pub fn decode(e: Env, raw: Val) -> Option<u32> {
        match Quantity::try_from_val(&e, &raw) {
            Ok(quantity) => Some(quantity.0),
            Err(_) => None,
        }
    }

    pub fn encode(e: Env, units: u32) -> Val {
        Quantity(units).into_val(&e)
    }

    pub fn set(e: Env, raw: Val) -> bool {
        let item: Result<Quantity, ConversionError> = raw.try_into_val(&e);
        match item {
            Ok(quantity) => {
                e.storage().instance().set(&STOCK, &quantity);
                true
            }
            Err(_) => false,
        }
    }

    pub fn get(e: Env) -> Option<u32> {
        let item: Option<Quantity> = e.storage().instance().get(&STOCK);
        match item {
            Some(quantity) => Some(quantity.0),
            None => None,
        }
    }

    pub fn fallback(e: Env, default: Val) -> u32 {
        // unwrap_or evaluates the default even when stock is present.
        let item = e.storage().instance().get::<_, Quantity>(&STOCK);
        item.unwrap_or(Quantity::from_val(&e, &default)).0
    }

    pub fn checked_read(e: Env, ticket: u32) -> u32 {
        // A missing or corrupt entry aborts the call and undoes this write.
        let store = e.storage().instance();
        store.set(&LAST_READ, &ticket);
        store.get::<_, Quantity>(&STOCK).unwrap().0
    }

    pub fn add(e: Env, units: u32) -> u32 {
        let updated = e
            .storage()
            .instance()
            .update(&STOCK, |old: Option<Quantity>| {
                Quantity(old.unwrap_or(Quantity(0)).0 + units)
            });
        updated.0
    }

    // Both containers store plain u32 words. Keep the private validation
    // policy inside the contract when sharing an inventory with a caller.
    pub fn bundle(e: Env, left: u32, right: u32) -> (Val, Val) {
        let mut row = Vec::from_array(&e, [Quantity(left), Quantity(0)]);
        row.set(1, Quantity(right));
        let spare = [Quantity(left), Quantity(right)];
        row.append(&Vec::from_slice(&e, &spare[..1]));
        row.push_back(Quantity(right));
        let mut bins = Map::from_array(
            &e,
            [(Quantity(2), Quantity(0)), (Quantity(1), Quantity(left))],
        );
        bins.set(Quantity(2), Quantity(right));
        (row.to_val(), bins.to_val())
    }

    // A missing quantity is a valid lookup. A bad tag or an out-of-range
    // word in an old inventory makes only that lookup invalid.
    pub fn slot(e: Env, raw: Val, index: u32) -> (bool, Option<u32>) {
        let row = Vec::<Quantity>::from_val(&e, &raw);
        match row.try_get(index) {
            Ok(Some(value)) => (true, Some(value.0)),
            Ok(None) => (true, None),
            Err(_) => (false, None),
        }
    }

    pub fn entry(e: Env, raw: Val, key: u32) -> (bool, Option<u32>) {
        let bins = Map::<Quantity, Quantity>::from_val(&e, &raw);
        match bins.try_get(Quantity(key)) {
            Ok(Some(value)) => (true, Some(value.0)),
            Ok(None) => (true, None),
            Err(_) => (false, None),
        }
    }

    // Use a requested quantity as a tier in the second inventory. A
    // required lookup also aborts on absence. Either kind of malformed
    // payload aborts the transaction and rolls back the ticket.
    pub fn pick(e: Env, requests: Val, tiers: Val, index: u32, required: bool) -> Option<u32> {
        let row = Vec::<Quantity>::from_val(&e, &requests);
        let bins = Map::<Quantity, Quantity>::from_val(&e, &tiers);
        e.storage().instance().set(&LAST_READ, &index);
        if required {
            let tier = row.get_unchecked(index);
            return Some(bins.get_unchecked(tier).0);
        }
        let tier = row.get(index)?;
        Some(bins.get(tier)?.0)
    }

    // Count rejected rows separately when auditing legacy inventory.
    pub fn scan(e: Env, raw: Val, tiers: Val, strict: bool) -> (u32, u32, u32) {
        let row = Vec::<Quantity>::from_val(&e, &raw);
        let bins = Map::<Quantity, Quantity>::from_val(&e, &tiers);
        assert!(row.len() <= 64 && bins.len() <= 64);
        let mut stock = 0u32;
        let mut capacity = 0u32;
        let mut rejected = 0u32;
        if strict {
            for q in row.iter() {
                stock += q.0;
            }
            for (_, q) in bins.iter() {
                capacity += q.0;
            }
        } else {
            for item in row.try_iter() {
                match item {
                    Ok(q) => stock += q.0,
                    Err(_) => rejected += 1,
                }
            }
            for item in bins.try_iter() {
                match item {
                    Ok((_, q)) => capacity += q.0,
                    Err(_) => rejected += 1,
                }
            }
        }
        (stock, capacity, rejected)
    }

    // A legacy manifest contains five independent inventory views. A
    // vacant slot uses Void. A declined allocation stores a contract error.
    pub fn manifest(e: Env, units: u32) -> (Val, Val, Val, Val, Val) {
        let slots = Vec::<Option<Quantity>>::from_array(&e, [Some(Quantity(units)), None]);
        let mut decisions = Map::<u32, Allocation>::new(&e);
        decisions.set(1, Ok(Quantity(units)));
        decisions.set(2, Err(AllocationError::Unavailable));
        let mut lots = Vec::<(Quantity, u32)>::new(&e);
        lots.push_back((Quantity(units), 42));
        let row = Vec::from_array(&e, [Quantity(units)]);
        let pallets = Vec::from_array(&e, [row]);
        let bins = Map::from_array(&e, [(1u32, Quantity(units))]);
        let zones = Map::from_array(&e, [(3u32, bins)]);
        (
            slots.to_val(),
            decisions.to_val(),
            lots.to_val(),
            pallets.to_val(),
            zones.to_val(),
        )
    }

    // Report validity, physical presence and the quantity separately.
    pub fn availability(e: Env, raw: Val, index: u32) -> (bool, bool, Option<u32>) {
        let slots = Vec::<Option<Quantity>>::from_val(&e, &raw);
        match slots.try_get(index) {
            Ok(Some(Some(q))) => (true, true, Some(q.0)),
            Ok(Some(None)) => (true, true, None),
            Ok(None) => (true, false, None),
            Err(_) => (false, true, None),
        }
    }

    // A known decline is a valid allocation record. An unknown error
    // code comes from the outer conversion failure and is still available.
    pub fn allocation(e: Env, raw: Val, key: u32) -> (bool, Option<u32>, Option<u32>) {
        let decisions = Map::<u32, Allocation>::from_val(&e, &raw);
        match decisions.try_get(key) {
            Ok(Some(Ok(q))) => (true, Some(q.0), None),
            Ok(Some(Err(AllocationError::Unavailable))) => (true, None, Some(7)),
            Ok(None) => (true, None, None),
            Err(reason) => (false, None, Some(reason.get_code())),
        }
    }

    pub fn lot(e: Env, raw: Val, index: u32) -> (bool, Option<(u32, u32)>) {
        let lots = Vec::<(Quantity, u32)>::from_val(&e, &raw);
        match lots.try_get(index) {
            Ok(Some((q, id))) => (true, Some((q.0, id))),
            Ok(None) => (true, None),
            Err(_) => (false, None),
        }
    }

    // Opening the two containers checks their outer tags. Their quantities
    // are validated only if a caller asks for a total from both locations.
    pub fn layers(e: Env, pallets: Val, zones: Val, total: bool) -> (bool, bool, Option<u32>) {
        let rows = Vec::<Vec<Quantity>>::from_val(&e, &pallets);
        let areas = Map::<u32, Map<u32, Quantity>>::from_val(&e, &zones);
        let pallet = rows.try_get(0);
        let zone = areas.try_get(3);
        if !total {
            return (
                matches!(pallet, Ok(Some(_))),
                matches!(zone, Ok(Some(_))),
                None,
            );
        }
        let first = pallet.unwrap().unwrap().get_unchecked(0);
        let second = zone.unwrap().unwrap().get_unchecked(1);
        (true, true, Some(first.0 + second.0))
    }
}
