//! One synchronously dispatched JSON-RPC message per call. Pointers into
//! these owned buffers are valid only until the next call on the same worker.
use crate::Server;
use std::cell::RefCell;

#[derive(Default)]
struct Bridge {
    server: Server,
    input: Vec<u8>,
    output: Vec<u8>,
}

thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::default();
}

#[no_mangle]
pub extern "C" fn input(len: usize) -> *mut u8 {
    BRIDGE.with_borrow_mut(|bridge| {
        bridge.input.resize(len, 0);
        bridge.input.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn dispatch() -> *const u8 {
    BRIDGE.with_borrow_mut(|bridge| {
        bridge.output.clear();
        if let Ok(message) = serde_json::from_slice(&bridge.input) {
            if let Some(reply) = bridge.server.handle(message) {
                serde_json::to_writer(&mut bridge.output, &reply).unwrap();
            }
        }
        bridge.output.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn output_len() -> usize {
    BRIDGE.with_borrow(|bridge| bridge.output.len())
}
