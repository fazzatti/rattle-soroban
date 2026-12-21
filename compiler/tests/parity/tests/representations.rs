use super::Pair;
use soroban_sdk::BytesN;

#[test]
fn a_point_parameter_has_the_same_wire_type_as_fixed_bytes() {
    let p = Pair::new("representations");
    let b = BytesN::from_array(p.env(), &[1u8; 96]);
    p.returns("echo", (&b,), &b);
}

#[test]
fn a_short_point_argument_fails_at_the_public_boundary() {
    let p = Pair::new("representations");
    let b = BytesN::from_array(p.env(), &[0u8; 95]);
    p.rejects("echo", (&b,));
}

#[test]
fn bls_first_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 96]);
    p.returns("bls_first", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn bls_second_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 192]);
    p.returns("bls_second", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn bls_field_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 48]);
    p.returns("bls_field", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn bls_quadratic_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 96]);
    p.returns(
        "bls_quadratic",
        (&data,),
        (&data, &data, &data, &data, &data),
    );
}

#[test]
fn bn_first_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 64]);
    p.returns("bn_first", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn bn_second_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 128]);
    p.returns("bn_second", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn bn_field_round_trips_bytes_and_value_views() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[3u8; 32]);
    p.returns("bn_field", (&data,), (&data, &data, &data, &data, &data));
}

#[test]
fn a_noncanonical_bls_base_value_traps() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[255u8; 48]);
    p.rejects("bls_field", (data,));
}

#[test]
fn the_second_bls_component_is_validated_even_if_the_first_is_zero() {
    let p = Pair::new("representations");
    let mut data = [0u8; 96];
    data[48] = 255;
    p.rejects("bls_quadratic", (BytesN::from_array(p.env(), &data),));
}

#[test]
fn the_first_bls_component_must_also_be_canonical() {
    let p = Pair::new("representations");
    let mut data = [0u8; 96];
    data[0] = 255;
    p.rejects("bls_quadratic", (BytesN::from_array(p.env(), &data),));
}

#[test]
fn a_noncanonical_bn_base_value_traps() {
    let p = Pair::new("representations");
    let data = BytesN::from_array(p.env(), &[255u8; 32]);
    p.rejects("bn_field", (data,));
}
