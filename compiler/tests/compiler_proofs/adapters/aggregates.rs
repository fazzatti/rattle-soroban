//! The optimized Wasm carries no private map or vector imports. Check
//! snapshots, reordering and discarded-field traps for every input word.
use super::*;

#[test]
fn record_construction_and_field_assignment_preserve_prior_copies() {
    let bytes = artifact(
        r#"#![dialect(Rust)]
#![soroban]
struct Entry<T> { old:T, new:T }
impl<T:Copy> Entry<T> {
    fn make(x:T,y:T)->Self {Self{ new:y,old:x }}
    fn fields(self)->(T,T){(self.old,self.new)}
}
#[contract] pub struct Book;
#[contractimpl] impl Book {
    pub fn remember(x:u32,y:u32)->u32 reads {} {
        let mut e=Entry::make(x,y);
        let prev=e.new;
        e.new=e.old;
        e.old=prev;
        let (left,right)=e.fields();
        left.wrapping_sub(right)
    }
    pub fn unused(x:u32,y:u32)->u32 reads {} {
        let e=Entry::make(x/y,x);
        e.new
    }
}"#,
    );
    let module = Module::parse(&bytes);
    let [x, y] = ["x", "y"].map(|s| BV::new_const(s, 64));
    let valid = Bool::and(&[x.extract(31, 0).eq(u32v(4)), y.extract(31, 0).eq(u32v(4))]);
    let difference = y.extract(63, 32).bvsub(x.extract(63, 32)).concat(u32v(4));
    for (method, value, allowed) in [
        ("remember", difference, valid.clone()),
        (
            "unused",
            x.clone(),
            Bool::and(&[valid, y.extract(63, 32).ne(u32v(0))]),
        ),
    ] {
        unsat(
            method,
            inequivalence(
                module.run(method, &[x.clone(), y.clone()]),
                Outcome {
                    word: value,
                    trap: allowed.not(),
                },
            ),
        );
    }
}
