use super::{compare, properties::prove, SAVED};

fn reject(before: &[u8], after: &[u8], reason: &str) {
    let offsets = SAVED
        .windows(before.len())
        .enumerate()
        .filter_map(|(i, bytes)| (bytes == before).then_some(i))
        .collect::<Vec<_>>();
    assert_eq!(offsets.len(), 1, "review the deployment fixture");
    let mut altered = SAVED.to_vec();
    altered[offsets[0]..offsets[0] + before.len()].copy_from_slice(after);
    assert!(compare(&altered, false).is_err());
    let error = prove(&altered, None).unwrap_err().to_string();
    assert!(error.contains(reason), "{error}");
}

#[test]
fn saved_module() {
    compare(SAVED, false).unwrap();
    prove(SAVED, None).unwrap();
}

#[test]
fn wrong_increment() {
    // i64.const 1, i64.add -> i64.const 2, i64.add
    reject(
        b"\x42\x01\x7c",
        b"\x42\x02\x7c",
        "increment: counterexample",
    );
}

#[test]
fn wrong_write_key() {
    reject(
        b"\x42\x8e\xf2\xb3\x9d\x8d\x05\x20\x00",
        b"\x42\x8e\xf4\xb3\x9d\x8d\x05\x20\x00",
        "increment: counterexample",
    );
}

#[test]
fn wrong_default() {
    reject(
        b"\x05\x42\x00\x0b\x42\x20",
        b"\x05\x42\x07\x0b\x42\x20",
        "get: counterexample",
    );
}

#[test]
fn wrong_result() {
    reject(
        b"\x1a\x20\x00\x0b",
        b"\x1a\x42\x04\x0b",
        "increment: counterexample",
    );
}

#[test]
fn overflow_guard_off_by_one() {
    // Allow 2^32 through the optimized guard.
    reject(
        b"\x42\xff\xff\xff\xff\x0f",
        b"\x42\x80\x80\x80\x80\x10",
        "increment: counterexample (raw=0xffffffff00000004)",
    );
}

#[test]
fn unknown_import() {
    reject(b"\x01l\x01_", b"\x01l\x01?", "unexpected import");
}
