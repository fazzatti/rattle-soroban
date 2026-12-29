#![no_std]
use soroban_sdk::{contract, contractimpl};

#[contract]
pub struct Mosaic;

#[contractimpl]
impl Mosaic {
    pub fn fit(a: u32, b: u32, end: u32) -> (Option<u32>, Option<u32>, Option<u32>) {
        let input = [a, b, 2u32, 3];
        let row = &input[..end as usize];
        let left = row.first_chunk::<2>().map(|v| v[1]);
        let right = row.last_chunk::<2>().map(|v| v[0]);
        let exact = row.as_array::<3>().map(|v| v[0] ^ v[1] ^ v[2]);
        (left, right, exact)
    }

    pub fn cut(a: u32, b: u32, n: u32) -> (u32, u32) {
        let row = [a, b, 5, 7];
        let (left, right) = row.split_at(n as usize);
        (
            left.last().copied().unwrap_or(0),
            right.first().copied().unwrap_or(0),
        )
    }

    pub fn checked(a: u32, b: u32, n: u32) -> Option<u32> {
        let row = [a, b, 5, 7];
        let (first, rest) = row.split_at_checked(n as usize)?;
        let head = first.split_first().map(|(x, _)| *x).unwrap_or(0);
        let tail = rest.split_last().map(|(x, _)| *x).unwrap_or(0);
        Some(head ^ tail)
    }

    pub fn join(a: u32, b: u32, n: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, b, 5, 7];
        if let Some((left, right)) = row.split_at_mut_checked(n as usize) {
            left.reverse();
            right.reverse();
        }
        let (front, back) = row.split_at_mut(2);
        front.swap_with_slice(back);
        (row[0], row[1], row[2], row[3])
    }

    pub fn edges(a: u32, b: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, 2u32, 3, b];
        let (x, xs) = row.split_first_mut().unwrap();
        *x = x.wrapping_add(xs[0]);
        let (y, ys) = row.split_last_mut().unwrap();
        *y = y.wrapping_sub(ys[2]);
        let (first, rest) = row.split_first_chunk::<2>().unwrap();
        let (other, last) = rest.split_last_chunk::<1>().unwrap();
        (first[0], first[1], other[0], last[0])
    }

    pub fn halves(a: u32, b: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, 7u32, 3, b];
        let (left, right) = row.split_first_chunk_mut::<2>().unwrap();
        left[0] ^= right[0];
        let (first, end) = row.split_last_chunk_mut::<2>().unwrap();
        end[1] ^= first[1];
        row.first_chunk_mut::<2>().unwrap().reverse();
        row.last_chunk_mut::<2>().unwrap().reverse();
        let all = row.as_mut_slice().as_mut_array::<4>().unwrap();
        all.swap(0, 3);
        (row[0], row[1], row[2], row[3])
    }

    pub fn slides(a: u32, b: u32, n: u32) -> (u32, u32) {
        let row = [a, 7u32, 3, b];
        let centers = row
            .windows(n as usize)
            .fold(0u32, |s, x| s.wrapping_add(x[0]));
        let spread = row
            .array_windows::<2>()
            .fold(0u32, |s, v| s ^ v[0].abs_diff(v[1]));
        (centers, spread)
    }

    pub fn blocks(a: u32, b: u32, n: u32) -> (u32, u32, u32, u32) {
        let row = [a, 7u32, b];
        let front = row
            .chunks(n as usize)
            .fold(0u32, |s, x| s.rotate_left(1) ^ x[0]);
        let back = row
            .rchunks(n as usize)
            .fold(0u32, |s, x| s.rotate_left(1) ^ x[0]);
        let head = row.rchunks_exact(n as usize).remainder().last().copied();
        let tail = row.chunks_exact(n as usize).remainder().first().copied();
        (front, back, head.unwrap_or(0), tail.unwrap_or(0))
    }

    pub fn stamp(a: u32, b: u32, n: u32) -> (u32, u32, u32) {
        let mut row = [a, 11u32, b];
        row.chunks_mut(n as usize).for_each(|x| x[0] ^= 1);
        row.rchunks_mut(n as usize).for_each(|x| x[0] ^= 2);
        (row[0], row[1], row[2])
    }

    pub fn full(a: u32, b: u32, n: u32) -> (u32, u32, u32) {
        let mut row = [a, 11u32, b];
        for x in row.chunks_exact_mut(n as usize) {
            x[0] ^= 4;
        }
        for x in row.rchunks_exact_mut(n as usize) {
            x[0] ^= 8;
        }
        (row[0], row[1], row[2])
    }

    pub fn extra(a: u32, b: u32, n: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, 11u32, b];
        let left = row.rchunks_exact_mut(n as usize).into_remainder();
        left.reverse();
        let right = row.chunks_exact_mut(n as usize).into_remainder();
        right.fill(5);
        let Some((x, xs)) = row.split_first_mut() else {
            return (0, 0, 0, 0);
        };
        *x = xs[0] ^ xs[1];
        let sum = match row.split_last() {
            Some((&y, before)) => y.wrapping_add(before[0]),
            None => 0,
        };
        (row[0], row[1], row[2], sum)
    }

    pub fn grid(a: u32, b: u32, c: u32) -> (u32, u32, u32, u32) {
        let mut row = [a, b, c];
        let (front, tail) = row.as_chunks::<2>();
        let left = front[0][0] ^ tail[0];
        let (head, last) = row.as_rchunks::<2>();
        let right = head[0] ^ last[0][0];
        let (whole, r) = row.as_chunks_mut::<2>();
        whole[0][1] ^= r[0];
        let (l, end) = row.as_rchunks_mut::<2>();
        end[0][1] ^= l[0];
        (left, right, row[1], row[2])
    }

    pub fn flat(a: u32, b: u32, c: u32, d: u32) -> (u32, u32, u32, u32) {
        let mut rows = [[a, b], [c, d]];
        let all = rows.as_flattened_mut();
        all.reverse();
        let entries = rows.as_flattened();
        (entries[0], entries[1], entries[2], entries[3])
    }

    pub fn text(a: u32, b: u32) -> (bool, bool, u32, u32, u32) {
        let row = [a as u8, 9u8, b as u8];
        let all = row.is_ascii();
        let eq = row.eq_ignore_ascii_case(&[b'a', 9u8, b'Z']);
        let start = row.trim_ascii_start().len();
        let end = row.trim_ascii_end().len();
        (
            all,
            eq,
            start as u32,
            end as u32,
            row.trim_ascii().len() as u32,
        )
    }

    pub fn case(a: u32, b: u32) -> (u32, u32, u32, u32) {
        let mut row = [a as u8, b as u8];
        row.make_ascii_uppercase();
        let [x, y] = row;
        row.make_ascii_lowercase();
        (x as u32, y as u32, row[0] as u32, row[1] as u32)
    }
}
