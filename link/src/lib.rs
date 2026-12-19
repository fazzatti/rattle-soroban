//! Cargo link target for Stellar CLI. All contract functions come from the Wasm object.
#![no_std]

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}
