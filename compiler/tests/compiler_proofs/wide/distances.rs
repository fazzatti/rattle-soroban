//! Compare to exact arithmetic with an extra bit. In particular, the
//! sign of a difference must be taken before it is narrowed and the
//! midpoint of a negative odd sum is rounded towards zero.
use super::*;

fn check(f: Format, midpoint: bool) {
    let ty = f.ty;
    let method = if midpoint { "midpoint" } else { "abs_diff" };
    let output = if midpoint {
        f
    } else if f.width == 64 {
        FORMATS[0]
    } else {
        FORMATS[2]
    };
    let bytes = compile(
        &format!("x:{ty},y:{ty}"),
        output.ty,
        &format!("x.{method}(y)"),
    );
    let args = ["x", "y"].map(|name| BV::new_const(name, 64));
    let mut trace = Trace {
        trap: Bool::and(&args.each_ref().map(|x| f.valid(x))).not(),
        events: vec![],
        replies: vec![],
    };
    let [a, b] = args
        .each_ref()
        .map(|x| f.extend(&f.unpack(x, &mut trace), 1));
    let exact = if midpoint {
        let sum = a.bvadd(&b);
        if f.signed {
            sum.bvsdiv(BV::from_u64(2, f.width + 1))
        } else {
            sum.bvlshr(BV::from_u64(1, f.width + 1))
        }
    } else {
        let d = a.bvsub(&b);
        d.bvslt(BV::from_u64(0, f.width + 1)).ite(&d.bvneg(), &d)
    };
    let expected = output.pack(
        &exact.extract(f.width - 1, 0),
        &Bool::from_bool(false),
        &mut trace,
    );
    let mut imports = f.imports.to_vec();
    *imports.last_mut().unwrap() = *output.imports.last().unwrap();
    let module = Module::with_imports(&bytes, &imports);
    let (actual, events) = module.scripted("run", &args, &trace.replies);
    unsat(
        &format!("{ty} {method}"),
        trace.counterexample(actual, &events, expected),
    );
}

#[test]
fn midpoint_matches_the_exact_sum_divided_by_two() {
    for f in FORMATS {
        check(f, true);
    }
}

#[test]
fn distance_is_the_magnitude_of_the_exact_difference() {
    for f in FORMATS {
        check(f, false);
    }
}
