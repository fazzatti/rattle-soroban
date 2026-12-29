#![no_std]
extern crate alloc;
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::any::Any;
use core::pin::Pin;
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Buffers;

#[contractimpl]
impl Buffers {
    pub fn settle(credit: u32, charge: u32) -> u32 {
        let pending = Box::<u32>::new_uninit();
        let funded = Box::write(pending, credit);
        let mut balance = Box::into_pin(funded);
        let fee = Box::pin(charge);
        balance.set((*balance).saturating_sub(*fee.as_ref().get_ref()));
        let mut receipt = Box::<u32>::new_zeroed();
        *receipt.write(*Pin::into_inner(balance))
    }

    pub fn route(first: u32, second: u32, swap: bool) -> (u32, u32) {
        let mut staging = Box::<[u32]>::new_uninit_slice(2);
        let pair = staging.write_copy_of_slice(&[first, second]);
        if swap {
            pair.swap(0, 1);
        }
        let mut sealed = Box::<[u32]>::new_zeroed_slice(2);
        let row = sealed.write_clone_of_slice(pair);
        (row[0], row[1])
    }

    pub fn retry(code: u32) -> u32 {
        let message: Box<dyn Any> = Box::new(code);
        let other = message.downcast::<bool>().unwrap_err();
        let value = other.downcast::<u32>().unwrap();
        let attempts = Box::leak(value);
        *attempts = attempts.saturating_add(1);
        *attempts
    }

    pub fn total(base: u32, extra: u32) -> u32 {
        let source = Vec::from([base, extra]);
        let slab: Box<[u32]> = source.into();
        let pair = Box::<[u32; 2]>::try_from(slab).unwrap();
        pair[0].saturating_add(pair[1])
    }

    pub fn detached(code: u32) -> bool {
        let position = Box::into_raw(Box::new(code));
        !position.is_null() && position.wrapping_add(1).wrapping_sub(1) == position
    }
}
