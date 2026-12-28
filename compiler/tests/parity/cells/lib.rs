#![no_std]
use core::mem::MaybeUninit;
use soroban_sdk::{contract, contractimpl};
#[contract]
pub struct Cells;
#[contractimpl]
impl Cells {
    pub fn cell(n: u32) -> (u32, u32, bool) {
        let mut x = MaybeUninit::new(n);
        let before = x.as_ptr();
        let after = x.as_mut_ptr();
        let first = x.write(n);
        *first ^= 1;
        let value = *first;
        let mut y = MaybeUninit::<u32>::zeroed();
        (value, *y.write(n), before == after.cast_const())
    }

    pub fn copy(n: u32, i: u32) -> (u32, u32, u32) {
        let source = [3u32, 5, n, 7];
        let mut buf = [MaybeUninit::uninit(); 3];
        let view = buf.write_copy_of_slice(&source[..i as usize]);
        view.reverse();
        let head = view[0];
        let again = buf.write_clone_of_slice(&source[1..]);
        again.swap(1, 2);
        (head, again[1], again[2])
    }

    pub fn locate(i: u32) -> (Option<u32>, Option<u32>) {
        let row = [7u32, 7, 7, 7];
        let elem = &row[i as usize];
        let window = &row[1..3];
        (
            window.element_offset(elem).map(|j| j as u32),
            row.element_offset(elem).map(|j| j as u32),
        )
    }

    pub fn span(i: u32, n: u32) -> (bool, bool, bool, bool) {
        let mut row = [0u32, 1, 2, 3];
        let p = row.as_ptr().wrapping_add(i as usize);
        let base = row.as_mut_ptr();
        let r = row[..n as usize].as_ptr_range();
        let m = row.as_mut_ptr_range();
        (
            r.contains(&p),
            r.is_empty(),
            m.start == base,
            m.end.cast_const() == p,
        )
    }
}
