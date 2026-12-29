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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    // Inspect the backing buffers only between calls, just as the worker
    // must. Checking pointer identity here needs no unsafe dereferences.
    fn send(message: &[u8]) -> Vec<u8> {
        let slot = input(message.len());
        BRIDGE.with_borrow_mut(|bridge| {
            assert_eq!(slot, bridge.input.as_mut_ptr());
            bridge.input.copy_from_slice(message);
        });
        let result = dispatch();
        let len = output_len();
        BRIDGE.with_borrow(|bridge| {
            assert_eq!(result, bridge.output.as_ptr());
            assert_eq!(len, bridge.output.len());
            bridge.output.clone()
        })
    }

    #[test]
    fn a_bad_frame_or_notification_cannot_repeat_an_earlier_reply() {
        let init = send(br#"{"id":1,"method":"initialize","params":{}}"#);
        let reply: Value = serde_json::from_slice(&init).unwrap();
        assert_eq!(reply["id"], 1);
        assert_eq!(reply["result"]["capabilities"]["hoverProvider"], true);
        assert!(send(b"{").is_empty());

        let stop = send(br#"{"id":2,"method":"shutdown","params":null}"#);
        let reply: Value = serde_json::from_slice(&stop).unwrap();
        assert_eq!(reply["id"], 2);
        assert!(reply.get("error").is_none());
        assert!(send(br#"{"method":"exit","params":null}"#).is_empty());
    }
}
