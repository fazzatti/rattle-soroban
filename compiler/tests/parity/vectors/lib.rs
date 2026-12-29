#![no_std]
use soroban_sdk::{contract, contractimpl, Env, Val, Vec};

#[contract]
pub struct Lists;

#[contractimpl]
impl Lists {
    pub fn rest(data: Vec<u32>, start: u32, end: u32) -> Vec<u32> {
        let mut page = start..=end;
        let _ = page.next();
        data.slice(page)
    }

    pub fn ends(items: Vec<u32>) -> (Option<u32>, Vec<u32>, Option<u32>, Vec<u32>) {
        let mut v = items;
        let a = v.pop_front();
        let copy = v.clone();
        let b = v.pop_back();
        (a, copy, b, v)
    }

    pub fn take(items: Vec<u32>) -> (u32, u32, Vec<u32>) {
        let mut v = items;
        let a = v.pop_back_unchecked();
        let b = v.pop_front_unchecked();
        (a, b, v)
    }

    pub fn bounds(items: Vec<u32>, i: u32) -> (bool, u32, Option<u32>, Option<u32>, Option<u32>) {
        (
            items.is_empty(),
            items.len(),
            items.first(),
            items.last(),
            items.get(i),
        )
    }

    pub fn at(items: Vec<u32>, i: u32) -> (u32, u32, u32) {
        (
            items.first_unchecked(),
            items.get_unchecked(i),
            items.last_unchecked(),
        )
    }

    pub fn edit(e: Env, n: u32, i: u32) -> (Vec<u32>, Vec<u32>) {
        let mut v: Vec<u32> = Vec::new(&e);
        v.push_front(7);
        v.push_back(3);
        v.insert(1, n);
        v.set(0, 1);
        v.push_front(n);
        let before = v.clone();
        v.remove(i);
        (before, v)
    }

    pub fn erase(items: Vec<u32>, i: u32) -> Vec<u32> {
        let mut v = items;
        v.remove_unchecked(i);
        v
    }

    pub fn find(items: Vec<u32>, n: u32) -> (bool, Option<u32>, Option<u32>) {
        (
            items.contains(n),
            items.first_index_of(n),
            items.last_index_of(n),
        )
    }

    pub fn combine(e: Env, n: u32) -> Vec<u32> {
        let mut a = Vec::from_array(&e, [n, 1u32]);
        let b = Vec::from_slice(a.env(), &[2u32, n]);
        let c = Vec::from_iter(&e, [n, 3u32]);
        a.append(&b);
        a.append(&c);
        a.extend_from_array::<1>([4u32]);
        a.extend_from_slice(&[n]);
        a
    }

    pub fn cut(v: Vec<u32>, i: u32, j: u32) -> (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>) {
        (v.slice(..i), v.slice(i..), v.slice(i..j), v.slice(i..=j))
    }

    pub fn total(items: Vec<u32>) -> u64 {
        assert!(items.len() <= 8);
        let mut sum = 0u64;
        for n in items.iter() {
            sum += n as u64;
        }
        sum
    }

    pub fn views(items: Vec<u32>) -> (Val, Val, Vec<Val>) {
        (*items.as_val(), items.to_val(), items.to_vals())
    }

    pub fn flatten(pages: Vec<Vec<u32>>) -> Vec<u32> {
        assert!(pages.len() <= 4);
        pages.concat()
    }

    pub fn tickets(e: Env, n: u32) -> (Vec<u32>, Vec<u32>) {
        let mut queue = Vec::from_iter(&e, 1u32..=3);
        let original = queue.clone();
        Extend::extend(&mut queue, [n, n]);
        queue.extend((0u32..3).rev().filter(|i| *i != 1));
        (original, queue)
    }

    pub fn merge(primary: Vec<u32>, extra: Vec<u32>) -> (Vec<u32>, Vec<u32>) {
        assert!(extra.len() <= 4);
        let mut queue = primary;
        queue.extend(&extra);
        (queue, extra)
    }

    pub fn newest(e: Env, pages: Vec<Vec<u32>>) -> Vec<Vec<u32>> {
        assert!(pages.len() <= 3);
        Vec::from_iter(&e, pages.iter().rev())
    }
}
