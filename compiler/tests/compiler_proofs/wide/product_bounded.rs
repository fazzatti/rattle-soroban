//! Fallback arithmetic in the emitted bounded I256 adapter, conditional
//! on successful Word and Pack and the existing unsigned MulHigh primitive.
//! Abstract each pair of multiplications by a fresh 128-bit product. Check
//! the operands at both sites, the carry chain and the final signed limbs.
//! This does not prove the range analysis or the XDR codec.
use super::*;
use wasm_encoder::{self as w, Instruction as I, ValType::I64};
use wasmparser::{Operator as Op, Parser, Payload, Validator};
use z3::ast::Ast;

// Exercise the real shared codec selection, with multiple wide writers
// and a tuple export. Only the product method contains multiplication.
const SOURCE: &str = r#"#![dialect(Rust)]
#![soroban]
use soroban_sdk::{contract,contractimpl,Env,I256,Symbol};
#[contract] pub struct Product;
#[contractimpl] impl Product {
    pub fn run(e:Env,a:i128,b:i128)->Option<i128> reads {} {
        I256::from_i128(&e,a).mul(&I256::from_i128(&e,b)).to_i128()
    }
    pub fn label(e:Env)->Symbol reads {} { Symbol::new(&e,"A_longKey9") }
    pub fn pair(a:u32,b:u32)->(u32,u32) reads {} { (a,b) }
}"#;

const PORTS: [(&str, &str, usize); 6] = [
    ("word", "0", 1),
    ("word", "1", 1),
    ("word", "3", 1),
    ("mul", "high", 2),
    ("pack", "signed", 4),
    ("mul", "low", 2),
];

// Start after the small-immediate shortcut (covered by immediates256).
// Replace only the fallback calls and native i64.mul instructions.
fn instrument(bytes: &[u8]) -> Vec<u8> {
    Validator::new().validate_all(bytes).unwrap();
    let mut imports = 0;
    let mut bodies = vec![];
    for entry in Parser::new(0).parse_all(bytes) {
        match entry.unwrap() {
            Payload::ImportSection(items) => {
                imports = items.count();
                for item in items {
                    let item = item.unwrap();
                    assert_ne!((item.module, item.name), ("i", "x"), "host i256_mul");
                }
            }
            Payload::CodeSectionEntry(body) => {
                let ops = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter_with_offsets()
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap();
                bodies.push((body, ops));
            }
            _ => {}
        }
    }
    let mut candidates = bodies.iter().filter(|(_, ops)| {
        ops.iter()
            .filter(|(op, _)| matches!(op, Op::Call { .. }))
            .count()
            == 11
            && ops.iter().any(|(op, _)| matches!(op, Op::I64Mul))
    });
    let (original, ops) = candidates.next().expect("missing bounded I256 product");
    assert!(candidates.next().is_none());
    let first = ops
        .iter()
        .position(|(op, _)| matches!(op, Op::Call { .. }))
        .unwrap()
        - 1;
    assert!(matches!(ops[first].0, Op::LocalGet { local_index: 0 }));
    assert!(first == 0 || matches!(ops[first - 1].0, Op::End));
    let ops = &ops[first..];
    assert_eq!(
        ops.iter()
            .filter(|(op, _)| matches!(op, Op::I64Mul))
            .count(),
        4
    );
    let calls = ops
        .iter()
        .filter_map(|(op, _)| match op {
            Op::Call { function_index } => Some(*function_index),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(calls.len(), 11);
    let targets = [calls[0], calls[1], calls[4], calls[6], calls[10]];
    // The object path of each Word helper names its offset in the
    // big-endian 32-byte payload immediately before calling NumericRead.
    for (id, offset) in targets.iter().zip([24, 16, 0]) {
        let (_, reader) = &bodies[(*id - imports) as usize];
        assert!(reader.windows(2).any(|ops| matches!(ops,
            [(Op::I64Const { value }, _), (Op::Call { .. }, _)] if *value == offset)));
    }
    let locals = original
        .get_locals_reader()
        .unwrap()
        .into_iter()
        .map(|x| {
            let (count, ty) = x.unwrap();
            assert_eq!(ty, wasmparser::ValType::I64);
            (count, I64)
        })
        .collect::<Vec<_>>();
    let mut body = w::Function::new(locals);
    for (ix, (op, start)) in ops.iter().enumerate() {
        let end = ops
            .get(ix + 1)
            .map_or(original.range().end, |entry| entry.1);
        match op {
            Op::Call { function_index } => {
                let port = targets.iter().position(|id| id == function_index).unwrap();
                body.instruction(&I::Call(port as u32));
            }
            Op::I64Mul => {
                body.instruction(&I::Call(5));
            }
            _ => {
                body.raw(bytes[*start..end].iter().copied());
            }
        }
    }
    let mut module = w::Module::new();
    let mut types = w::TypeSection::new();
    let mut imports = w::ImportSection::new();
    for (i, (ns, name, arity)) in PORTS.into_iter().enumerate() {
        types.ty().function(vec![I64; arity], [I64]);
        imports.import(ns, name, w::EntityType::Function(i as u32));
    }
    module.section(&types).section(&imports);
    module.section(w::FunctionSection::new().function(3)); // two i64 arguments
    module.section(w::ExportSection::new().export("step", w::ExportKind::Func, PORTS.len() as u32));
    module.section(w::CodeSection::new().function(&body));
    module.finish()
}

// Check each rewrite on independent inputs before instantiating it below.
// This avoids bit-blasting the composition of several 128-bit additions
// followed by a 256-bit negation.
fn add_digit(product: &BV, digit: &BV) -> BV {
    let low = product.extract(63, 0).bvadd(digit);
    let high = product.extract(127, 64).bvadd(flag(low.bvult(digit), 64));
    high.concat(low)
}

fn negate(value: &BV) -> BV {
    let mut out = value.extract(63, 0).bvneg();
    for start in [64, 128, 192] {
        let borrow = value.extract(start - 1, 0).ne(BV::from_u64(0, start));
        let digit = value
            .extract(start + 63, start)
            .bvneg()
            .bvsub(flag(borrow, 64));
        out = digit.concat(out);
    }
    out
}

#[test]
fn one_carry_and_each_signed_borrow_have_their_full_width_meanings() {
    let p = BV::new_const("product", 128);
    let d = BV::new_const("digit", 64);
    let z = BV::new_const("magnitude", 256);
    unsat(
        "add one digit",
        add_digit(&p, &d).ne(p.bvadd(d.zero_ext(64))),
    );
    unsat("negate all four digits", negate(&z).ne(z.bvneg()));
}

fn difference(bytes: &[u8], operands: [BV; 2], products: [BV; 4]) -> Bool {
    let [a, b] = operands;
    let digit = |x: &BV, n: u32| x.extract(64 * n + 63, 64 * n);
    let lo = |x: &BV| digit(x, 0);
    let hi = |x: &BV| digit(x, 1);
    let zero = BV::from_u64(0, 256);
    let bound = word(1 << 63).concat(word(0)).zero_ext(128);
    let in_range = |x: &BV| Bool::and(&[x.bvsge(bound.bvneg()), x.bvsle(&bound)]);
    let abs = |x: &BV| x.bvslt(&zero).ite(&x.bvneg(), x);
    let (x, y) = (abs(&a), abs(&b));
    let top = Bool::or(&[hi(&a).ne(word(0)), hi(&b).ne(word(0))]);
    let wide = Bool::or(&[
        x.bvugt(word(u64::MAX).zero_ext(192)),
        y.bvugt(word(u64::MAX).zero_ext(192)),
    ]);
    let yes = Bool::from_bool(true);
    let handles = ["left", "right"].map(|name| BV::new_const(name, 64));
    let mut trace = Trace {
        trap: yes.not(),
        events: vec![],
        replies: vec![],
    };
    let mut observe = |import, enabled: &Bool, args: &[BV], value| {
        trace.events.push(Event {
            enabled: enabled.clone(),
            args: args.to_vec(),
            memory: wasm::empty_memory(),
        });
        trace.replies.push(Reply {
            import,
            word: value,
            trap: yes.not(),
        });
    };
    for (handle, n) in [(0, 0), (0, 1), (1, 0), (1, 1), (0, 3), (1, 3)] {
        let value = digit([&a, &b][handle], n);
        let (port, guard) = if n == 3 {
            (2, &top)
        } else {
            (n as usize, &yes)
        };
        observe(port, guard, std::slice::from_ref(&handles[handle]), value);
    }
    for (i, p) in products.iter().enumerate() {
        let args = [digit(&x, i as u32 % 2), digit(&y, i as u32 / 2)];
        let guard = if i == 0 { &yes } else { &wide };
        observe(3, guard, &args, hi(p));
        observe(5, guard, &args, lo(p));
    }

    // For real 64-bit factors none overflows: (B-1)^2 + 2(B-1) = B²-1.
    // Thus the high digits feed the next column at exactly weight B.
    let [p, q, r, s] = products;
    let left = add_digit(&q, &hi(&p));
    let right = add_digit(&r, &lo(&left));
    let last = add_digit(&add_digit(&s, &hi(&left)), &hi(&right));
    let full = last.concat(lo(&right)).concat(lo(&p));
    let magnitude = wide.ite(&full, &p.zero_ext(128));
    let negative = a.bvslt(&zero).xor(b.bvslt(&zero));
    let result = negative.ite(&negate(&magnitude), &magnitude);
    let packed = BV::new_const("packed", 64);
    observe(
        4,
        &yes,
        &[0, 1, 2, 3].map(|n| digit(&result, n)),
        packed.clone(),
    );
    let module = Module::with_imports(bytes, &PORTS);
    let (out, events) = module.scripted("step", &handles, &trace.replies);
    Bool::and(&[
        in_range(&a),
        in_range(&b),
        trace.counterexample(out, &events, packed),
    ])
    .simplify()
}

#[test]
fn bounded_product_routes_limbs_and_restores_the_signed_result() {
    let mut bytes = instrument(&artifact(SOURCE));
    let inputs = ["a", "b"].map(|n| BV::new_const(n, 256));
    let products = ["p", "q", "r", "s"].map(|n| BV::new_const(n, 128));
    unsat(
        "bounded signed product cells",
        difference(&bytes, inputs, products),
    );

    // Invent a carry on equality. Both factors 2^64 are in range, and
    // the only nonzero partial product is the last (1 * 1).
    let mut sites = vec![];
    for payload in Parser::new(0).parse_all(&bytes) {
        if let Payload::CodeSectionEntry(body) = payload.unwrap() {
            for op in body
                .get_operators_reader()
                .unwrap()
                .into_iter_with_offsets()
            {
                if let (Op::I64LtU, at) = op.unwrap() {
                    sites.push(at);
                }
            }
        }
    }
    assert_eq!(sites.len(), 4);
    assert_eq!(bytes[sites[0]], 0x54);
    bytes[sites[0]] = 0x58; // i64.le_u
    let factor = word(1).concat(word(0)).zero_ext(128);
    let witness = difference(
        &bytes,
        [factor.clone(), factor],
        [0, 0, 0, 1].map(|n| BV::from_u64(n, 128)),
    );
    assert_eq!(solver_for(witness).check(), SatResult::Sat);
}
