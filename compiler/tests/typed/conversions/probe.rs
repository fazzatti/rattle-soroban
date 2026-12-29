#![no_std]
//! Positive and negative trait assertions, compiled for the guest target.
//! rustc +1.96.0 --edition=2021 --target=wasm32v1-none --crate-type=lib --emit=metadata -o target/conversions.rmeta compiler/tests/typed/conversions/probe.rs

use core::char::{CharTryFromError, TryFromCharError};
use core::convert::Infallible;
use core::num::TryFromIntError;

include!("inventory.rs");

fn checked<S, D, E>()
where
    S: TryInto<D, Error = E>,
    D: TryFrom<S, Error = E>,
{
}

fn total<S: Into<D>, D: From<S>>() {}

// The inferred argument has a unique choice () unless the impl under
// test also supplies a second choice, in which case rustc reports E0283.
macro_rules! absent {
    ($ty:ty, $bound:path) => {{
        trait Unique<K> {
            fn witness() {}
        }
        impl<T> Unique<()> for T {}
        impl<T: $bound> Unique<u8> for T {}
        let _ = <$ty as Unique<_>>::witness;
    }};
}

macro_rules! pair {
    ($src:ident, $dst:ident, Infallible) => {
        total::<$src, $dst>();
        checked::<$src, $dst, Infallible>();
    };
    ($src:ident, $dst:ident, Unsupported) => {
        absent!($src, Into<$dst>);
        absent!($dst, From<$src>);
        absent!($src, TryInto<$dst>);
        absent!($dst, TryFrom<$src>);
    };
    ($src:ident, $dst:ident, $err:ident) => {
        checked::<$src, $dst, $err>();
        absent!($src, Into<$dst>);
        absent!($dst, From<$src>);
    };
}

macro_rules! row {
    ($src:ident; $($err:ident: [$($dst:ident),+],)+) => {
        $($(pair!($src, $dst, $err);)+)+
    };
}

pub fn verify_primitive_conversions() {
    conversion_rows!(row);
}
