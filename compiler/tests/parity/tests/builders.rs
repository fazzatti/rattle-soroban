use super::Pair;
use soroban_sdk::{vec, BytesN, Val, Vec};

#[test]
fn builders_preserve_the_order_and_omit_env() {
    let p = Pair::new("builders");
    for (n, fast) in [(0u32, true), (50, false), (u32::MAX, true)] {
        p.returns(
            "pack",
            (n, fast),
            (
                (n, fast),
                Vec::<Val>::new(p.env()),
                vec![p.env(), n],
                (n, fast),
            ),
        );
    }
}

#[test]
fn sizes_work_in_values_types_and_repetitions() {
    let p = Pair::new("builders");
    p.returns(
        "widths",
        (),
        (48u32, 96u32, 96u32, 192u32, 32u32, 64u32, 128u32),
    );
    p.returns("blank", (), BytesN::from_array(p.env(), &[0; 32]));
}
