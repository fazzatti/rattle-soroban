use super::Pair;
use soroban_sdk::Bytes;

#[test]
fn reservations_and_shrinking_follow_the_allocation_not_the_length() {
    let p = Pair::new("reservations");
    for (items, extra) in [
        (0u32, 0u32),
        (1, 0),
        (1, 3),
        (2, 8),
        (4, 1),
        (7, 7),
        (7, 8),
        (u32::MAX, u32::MAX),
    ] {
        let initial = (items % 8) as usize;
        let additional = (extra % 9) as usize;
        let mut batch = Vec::with_capacity(initial);
        batch.push(items);
        batch.reserve(additional);
        let room = batch.capacity();
        batch.reserve_exact(additional + 8);
        let reserved = batch.capacity();
        batch.shrink_to(initial);
        let kept = batch.capacity();
        batch.shrink_to_fit();
        p.returns(
            "quota",
            (items, extra),
            (
                room as u32,
                reserved as u32,
                kept as u32,
                batch.capacity() as u32,
            ),
        );
        let mut charges = Vec::from([items, items.wrapping_add(1)]);
        let additional = if extra == u32::MAX {
            usize::MAX
        } else {
            additional
        };
        let accepted = charges.try_reserve(additional).is_ok();
        let before = charges.capacity();
        let extended = charges
            .try_reserve_exact(additional.saturating_add(8))
            .is_ok();
        p.returns(
            "budget",
            (items, extra),
            (accepted, before as u32, extended, charges.capacity() as u32),
        );
    }
}

#[test]
fn spare_cells_do_not_publish_uncommitted_values_and_packets_keep_their_order() {
    let p = Pair::new("reservations");
    for (first, second) in [
        (0u32, 0u32),
        (2, 3),
        (7, 255),
        (8, 256),
        (255, 254),
        (u32::MAX, u32::MAX),
        (1, u32::MAX),
    ] {
        p.returns(
            "stage",
            (first, second),
            (second.wrapping_add(1), first % 8 + 1, 1u32),
        );
        p.returns(
            "seal",
            (first, second),
            (true, 2u32, first % 8 + 2, first.wrapping_add(second)),
        );
        let bytes = [(second as u8).wrapping_add(1), first as u8];
        p.returns(
            "packet",
            (first, second),
            Bytes::from_slice(p.env(), &bytes),
        );
    }
}

#[test]
fn utf8_views_share_the_exact_start_and_end_of_the_encoded_scalar() {
    let p = Pair::new("reservations");
    for code in [0u32, 1, 2, 3, u32::MAX] {
        let scalar = if code & 1 == 0 { 'é' } else { '🌊' };
        let mut bytes = [0u8; 4];
        let encoded = scalar.encode_utf8(&mut bytes);
        p.returns(
            "text_span",
            (code,),
            (true, encoded.len() as u32, encoded.as_bytes()[0] as u32),
        );
    }
}
