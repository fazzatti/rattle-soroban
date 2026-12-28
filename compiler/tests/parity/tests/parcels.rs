use super::Pair;

#[test]
fn private_generic_sums_preserve_their_concrete_payload_types() {
    let guests = Pair::new("parcels");
    for (first, next) in [(0u32, u32::MAX), (10, 11), (7, 7)] {
        guests.returns("select", (first, next, true), (next, true));
        guests.returns("select", (first, next, false), (first, false));
    }
}

#[test]
fn recursive_vector_edges_retain_the_selected_parcel() {
    let guests = Pair::new("parcels");
    for (first, next) in [(0u32, u32::MAX), (11, 3)] {
        guests.returns("last", (first, next, true), next);
        guests.returns("last", (first, next, false), first);
    }
}
