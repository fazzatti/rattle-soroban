//! Sized Box<T> owns an ordinary private value without exposing pointers.
use crate::{diagnostic, model, proof_error};
use rattle_soroban::{compile_unverified, inspect_sdk_wasm};

fn source(body: &str) -> String {
    format!("extern crate alloc; use alloc::boxed::Box; {body}")
}

#[test]
fn following_and_updating_generic_chains_preserves_the_sdk_interface() {
    let source = include_str!("../../parity/chains/contract.rt");
    let reference = &*crate::plain(include_str!("../../parity/chains/contract.rt"));
    let body = source
        .strip_prefix("#![dialect(Rust)]\n#![soroban]\n")
        .unwrap();
    model(body);
    let err = proof_error(&body.replace("if apply { next } else { first }", "first"));
    assert!(err.contains("ensures"), "{err}");
    let module = compile_unverified(source).unwrap();
    assert_eq!(module.wasm, compile_unverified(reference).unwrap().wasm);
    let artifact = inspect_sdk_wasm(&module.wasm).unwrap();
    assert_eq!(artifact.functions.len(), 2);
    assert_eq!(artifact.specification.len(), 2);
}

#[test]
fn explicit_self_types_preserve_owned_boxes_and_trait_dispatch() {
    model(&source(
        r#"
        struct Amount(u32);
        impl Amount{
            fn read(self:&Self)->u32{self.0}
            fn set(self:&mut Self,n:u32){self.0=n;}
            fn into(self:Self)->u32{self.0}
        }
        trait Take{fn consume(self: Box<Self>)->u32;}
        impl Take for Amount { fn consume(self:Box<Self>)->u32{(*self).into()} }
        #[contract]pub fn run()->bool ensures{result}{
            let mut b=Box::new(Amount(3));
            b.set(4);
            let first=b.read();
            first==4 && b.consume()==4 && Box::new(Amount(8)).consume()==8
                && Take::consume(Box::new(Amount(1)))==1 && Box::new(Box::new(Amount(2))).consume()==2
        }
    "#,
    ));
    for (expression, expected) in [
        ("Amount(1).into()", "owned Box<Self>"),
        ("let b=Box::new(Amount(1)); (&b).into()", "through a borrow"),
    ] {
        let body = format!("struct Amount(u32); impl Amount{{fn into(self:Box<Self>)->u32{{self.0}}}} #[contract]pub fn run()->u32{{{expression}}}");
        let error = diagnostic(&source(&body));
        assert!(error.contains(expected), "{expression}: {error}");
    }
}

#[test]
fn assignment_reborrow_and_private_helpers_restore_every_box_layer() {
    model(&source(
        r#"
        fn swap<T>(p:&mut Box<T>, t:T) { **p = t; }
        fn take<T>(p:Box<T>)->T { *p }
        fn read(p:&Box<u32>)->u32 { **p }
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=Box::<u32>::new(1);
            let v=&mut *a;
            *v+=2;
            let first=read(&a);
            let q=a.as_mut();
            *q=4;
            let second=*a.as_ref();
            swap(&mut a,5u32);
            let mut b=Box::from(Box::new(*a));
            **b+=1;
            let saved=take(*b);
            let mut c:Box<u32>=Box::default();
            *c=*Box::new(7);
            first==3 && second==4 && *a==5 && saved==6 && *c==7
        }
    "#,
    ));
}

#[test]
fn receiver_resolution_and_field_assignment_follow_nested_boxed_places() {
    model(&source(
        r#"
        struct Balance(u32);
        impl Balance {
            fn credit(&mut self,n:u32)->Option<u32>{
                self.0+=1;
                self.0=self.0.checked_add(n)?;
                Some(self.0)
            }
            fn read(&self)->u32{self.0}
            fn same<T>(&self,t:T)->T{t}
        }
        struct Account { amount:Box<Balance> }
        #[contract]pub fn run()->bool ensures{result}{
            let mut a=Account{amount:Box::new(Balance(2))};
            let mut b=Box::new(Box::new(Balance(8)));
            a.amount.0+=3;
            let first=a.amount.credit(1);
            let second=b.credit(u32::MAX);
            b.0+=1;
            let now=Box::new(Balance(3)).read();
            let ok=Box::new(Balance(2)).same::<bool>(true);
            first==Some(7u32) && a.amount.read()==7 && second.is_none() &&
                b.read()==10 && ok && now==3
        }
    "#,
    ));
}

#[test]
fn a_recursive_payload_mutation_keeps_writes_to_its_siblings() {
    model(&source(
        r#"
        enum Node{End, Link{next:Box<Self>, amount:u32}}
        impl Node {
            fn set(&mut self,n:u32){
                if let Self::Link{amount,..}=self{ *amount=n; }
            }
            fn read(&self)->u32 {
                match self { Self::End=>0, Self::Link{amount,..}=>*amount }
            }
        }
        #[contract]pub fn run()->u32 ensures{result==11}{
            let tail=Box::new(Node::Link{amount:3,next:Box::new(Node::End)});
            let mut head=Box::new(Node::Link{amount:1,next:tail});
            if let Node::Link{amount,next}=head.as_mut(){
                *amount=5;
                next.set(4);
            }
            if let Node::Link{amount,..}=&mut *head { *amount+=2; }
            match head.as_ref(){
                Node::Link{amount,next}=>*amount+next.read(),
                Node::End=>0,
            }
        }
    "#,
    ));
}

#[test]
fn boxed_void_stays_distinct_from_none_and_boxed_errors_from_success() {
    model(&source(
        r#"
        fn unit()->Option<Box<()>> {Some(Box::new(()))}
        fn amount()->Result<Box<u32>,u32>{Ok(Box::new(4))}
        #[contract]pub fn run()->bool ensures{result}{
            let mut present=Box::<Option<u32>>::new(Some(2));
            let mut failure=Box::<Result<u32,u32>>::new(Err(3));
            if let Some(n)=present.as_mut(){ *n+=2; }
            if let Err(e)=&mut *failure { *e=1; }
            let x=amount().unwrap();
            unit().is_some() && (*present).unwrap()==4 && (*failure).unwrap_err()==1 && *x==4
        }
    "#,
    ));
}

#[test]
fn dependency_aliases_and_generic_vector_edges_retain_concrete_types() {
    model(
        r#"
        extern crate alloc;
        use alloc::boxed::Box as Owned;
        use alloc::vec::Vec as Items;
        enum Batch<T>{Single(T),Many(Items<Self>)}
        impl<T:Copy> Batch<T>{
            fn last(self,fallback:T)->T{
                match self {
                    Self::Single(n)=>n,
                    Self::Many(mut values)=>match values.pop(){
                        Some(Self::Single(n))=>n,
                        _=>fallback,
                    }
                }
            }
        }
        #[contract]pub fn run(a:u32,b:u32)->u32 ensures{result==b}{
            let x=Batch::Single(a);
            let y=Batch::Single(b);
            let batch=Batch::Many(alloc::vec![x,y]);
            let owned:Owned<Batch<u32>>=alloc::boxed::Box::new(batch);
            owned.last(0)
        }
    "#,
    );
}

#[test]
fn raw_addresses_invalid_shapes_overlapping_borrows_and_box_exports_fail_closed() {
    for (body, message) in [
        ("#[contract]pub fn run(x:Box<u32>){}", "Box is local"),
        ("#[contract]pub fn run()->Box<u32>{Box::new(1)}", "Box is local"),
        ("#[contracttype]struct Leak{v:Box<u32>} #[contract]pub fn run(){}", "Box is local"),
        ("#[contract]pub fn run(x:Box<u32,u32>){}", "exactly one pointee type"),
        ("#[contract]pub fn run(){let b=Box::new(1u32); *b=2;}", "mutable"),
        ("#[contract]pub fn run(){let b=Box::new(1u32); let v=b.as_mut();}", "mutable"),
        ("#[contract]pub fn run(){let b=Box::new(1u32); let mut shared=&b; *shared.as_mut()=2;}", "shared borrow"),
        ("#[contract]pub fn run(){let mut b=Box::new(1u32); let p=b.as_mut(); *b=2; *p=1;}", "borrow"),
        ("#[contract]pub fn run(){let b=Box::<u32,u32>::new(1);}", "exactly one pointee type"),
        ("#[contract]pub fn run(){let b=Box::<4>::new(1);}", "sized Box pointee type"),
        ("#[contract]pub fn run(){let b=Box::default();}", "specify the Box default type"),
        ("#[contract]pub fn run(){let b=Box::new::<u32>(1);}", "type argument on Box"),
        ("#[contract]pub fn run(){let b=Box::from_raw(Box::new(1));}", "unsupported alloc::boxed::Box operation"),
        ("struct Bad{child:Bad} #[contract]pub fn run(){}", "recursive"),
        ("enum Loop<T>{Deep(Box<Loop<u32>>)} #[contract]pub fn run(){let x:Loop<u32>=Loop::Deep(Box::new(1));}", "recursive"),
    ] {
        let err = diagnostic(&source(body));
        assert!(err.contains(message), "{body}: {err}");
    }
}

#[test]
fn named_and_tuple_lists_resolve_only_the_selected_recursive_edge() {
    model(&source(
        r#"
        #[derive(Default,Clone)]
        struct List<T>{ head:T, next:Option<Box<Self>> }
        impl<T> List<T>{
            fn push(self, head:T)->Self{Self{head,next:Some(Box::new(self))}}
            fn second(self, fallback:T)->T{
                match self.next{
                    Some(node)=>node.head,
                    None=>fallback,
                }
            }
        }
        struct Entry(bool, Option<Box<Self>>);
        #[contract]pub fn run(n:u32,m:u32)->bool ensures{result}{
            let empty=List::<u32>::default();
            let one=List{head:n,next:None};
            let two=one.push(m);
            let flag=Entry(false,Some(Box::new(Entry(true,None))));
            let value=match flag.1{ Some(node)=>node.0, None=>flag.0 };
            let mut boxed=Box::new(List{head:n,next:None});
            let saved=boxed.clone();
            boxed.head=m;
            value && empty.second(m)==m && two.second(0)==n && saved.head==n && boxed.head==m
        }
    "#,
    ));
}

#[test]
fn optional_indirection_preserves_const_generics_and_typed_box_receivers() {
    model(&source(
        r#"
        struct Block<T,const N:usize>{values:[T;N],next:Option<Box<Self>>}
        impl<T:Copy,const N:usize> Block<T,N>{
            fn first(self: Box<Self>)->T{self.values[0]}
        }
        enum Item<T>{Value(T),Next(Option<Box<Self>>)}
        #[contract]pub fn run(a:u32,b:u32)->u32 ensures{result==a}{
            let head=Block{values:[a,b], next:None};
            let tail=Block{values:[b,a], next:Some(Box::new(head))};
            let x=match tail.next{Some(node)=>node.first(), None=>0};
            let item=Item::Next(Some(Box::new(Item::Value(x))));
            match item {
                Item::Next(Some(next))=>match *next{Item::Value(n)=>n,_=>0},
                _=>0,
            }
        }
    "#,
    ));
}

#[test]
fn recursive_vector_fields_have_empty_derived_defaults() {
    model(&source(
        r#"
        #[derive(Default)]
        struct Tree<T>{value:T, children:alloc::vec::Vec<Self>}
        struct Pair<T>(T,Option<alloc::vec::Vec<Pair<T>>>);
        #[contract]pub fn run()->bool ensures{result}{
            let tree=Tree::<u32>::default();
            let pair=Pair(1u32,Some(alloc::vec![Pair(2u32,None)]));
            let children=pair.1.unwrap();
            tree.value==0 && tree.children.is_empty() && children[0].0==2
        }
    "#,
    ));
}

#[test]
fn nonterminating_defaults_and_malformed_recursive_edges_are_diagnostics() {
    for (body, expected) in [
        ("#[derive(Default)]struct Loop<T>{head:T,next:Box<Self>} #[contract]pub fn run(){let v=Loop::<u32>::default();}", "terminating variant"),
        ("struct Bad{child:Option<Self>} #[contract]pub fn run(){}", "recursive"),
        ("struct Bad<T>{value:T,child:Option<Self>} #[contract]pub fn run(){let b=Bad{value:1u32,child:None};}", "recursive"),
        ("enum Bad{V(Box<3>)} #[contract]pub fn run(){}", "pointee type"),
        ("enum Bad{V(Option<Box>)} #[contract]pub fn run(){}", "pointee type"),
        ("struct Bad(u32); impl Bad{fn f(#[doc=\"bad\"] self){}} #[contract]pub fn run(){}", "use self"),
    ] {
        let err = diagnostic(&source(body));
        assert!(err.contains(expected), "{body}: {err}");
    }
}

#[test]
fn boxed_arrays_are_written_through_each_receiver_form() {
    let body = source(
        r#"
        #[contract]pub struct Warehouse;
        #[contractimpl]impl Warehouse {
            pub fn run()->bool ensures{result}{
                let mut row=Box::new([1u32,2,3]);
                (*row).reverse();
                let first=row[0];
                row.as_mut().reverse();
                let next=row[0];
                row.reverse();
                row[1]+=2;
                (*row)[0]=8;
                let held=row.get_mut(2);
                *held.unwrap()+=4;
                let slice=&mut row[1..];
                slice.reverse();
                first==3 && next==1 && row[0]==8 && row[1]==5 && row[2]==4
            }
        }
    "#,
    );
    model(&body);
    let err = proof_error(&body.replace("first==3", "first==1"));
    assert!(err.contains("ensures"), "{err}");
}

#[test]
fn boxed_array_mutations_need_an_exclusive_receiver_and_one_index_evaluation() {
    model(&source(
        r#"
        #[contract]pub fn check()->bool ensures{result}{
            let mut data=Box::new(Box::new([[2u32,3],[4,5]]));
            let mut i=0u32;
            data[{i+=1;i as usize}][1]+=2;
            let pending=&mut data[0][0];
            *pending=9;
            data[0][0]==9 && data[1][1]==7 && i==1
        }
    "#,
    ));
    for (call, reason) in [
        ("row.as_ref().reverse();", "shared receiver"),
        ("row.reverse();", "mutable local"),
    ] {
        let bad = source(&format!(
            "#[contract]pub fn check(){{let row=Box::new([1u32,2]); {call} }}"
        ));
        let error = diagnostic(&bad);
        assert!(error.contains(reason), "{bad}: {error}");
    }
}

#[test]
fn box_aliases_and_trait_consumers_distinguish_shared_and_owned_fields() {
    model(&source(
        r#"
        struct Credit(u32);
        struct Wallet(Box<Credit>);
        impl Credit{fn value(&self)->u32{self.0}}
        trait Settle{fn settle(self:Box<Self>)->u32;}
        impl Settle for Credit{fn settle(self:Box<Self>)->u32{self.0}}
        fn credit(n:u32)->Box<Credit>{Box::new(Credit(n))}
        fn amount(n:u32)->Box<u32>{Box::new(n)}
        #[contract]pub fn run()->bool ensures{result}{
            let a=credit(1);
            let b=Wallet(credit(2));
            let c=Box::new(credit(3));
            let mut d=Box::new(amount(4));
            let cursor=d.as_mut().as_mut();
            *cursor+=2;
            a.as_ref().value()==1 && Settle::settle(a)==1 &&
                b.0.settle()==2 && (*c).settle()==3 && *amount(4)==4 && **d==6
        }
    "#,
    ));
    let bad = source(
        r#"
        #[contract]pub fn run()->bool
            ensures{match Some(Box::new(1u32)){ Some(mut x)=>*x.as_mut()==1, None=>false }}
        {true}
    "#,
    );
    let error = diagnostic(&bad);
    assert!(error.contains("mutable views"), "{error}");
}

#[test]
fn indirect_options_and_generic_heap_owners_keep_their_full_type() {
    model(&source(
        r#"
        use alloc::collections::VecDeque;
        struct Status<T>(Option<(T,T)>);
        fn keep<T>(x:T)->T{x}
        #[contract]pub fn run()->bool ensures{result}{
            let a=keep(Box::new(4u32));
            let d=keep(VecDeque::<u32>::new());
            let pair=Status(Some((1u32,2u32)));
            let (x,y)=pair.0.unwrap();
            *a==4 && d.is_empty() && x==1 && y==2
        }
    "#,
    ));
}
