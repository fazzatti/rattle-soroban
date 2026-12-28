//! Rust sub-word arithmetic has a narrower overflow boundary than the
//! Soroban register that carries it. Quantify across all discarded bits.
use super::*;

#[path = "narrow/ascii.rs"]
mod ascii;
#[path = "narrow/conversions.rs"]
mod conversions;
#[path = "narrow/escape.rs"]
mod escape;

fn extend(n: &BV, signed: bool, bits: u32) -> BV {
    let extra = bits - n.get_size();
    if signed {
        n.sign_ext(extra)
    } else {
        n.zero_ext(extra)
    }
}

#[test]
fn local_words_keep_their_rust_width_after_casting_a_wire_argument() {
    let x = BV::new_const("x", 64);
    let y = BV::new_const("y", 64);
    for width in [8, 16] {
        let a = x.extract(31 + width, 32);
        let b = y.extract(31 + width, 32);
        for signed in [true, false] {
            let tag = u32v(if signed { 5 } else { 4 });
            let carrier = if signed { "i32" } else { "u32" };
            let ty = format!("{}{width}", &carrier[..1]);
            let input = format!("a:{carrier}, b:{carrier}");
            let locals = format!("let a=a as {ty}; let b=b as {ty};");
            let bad = Bool::or(&[x.extract(31, 0).ne(&tag), y.extract(31, 0).ne(&tag)]);
            let l = extend(&a, signed, 64);
            let r = extend(&b, signed, 64);
            for (method, operator, wide) in [
                ("add", "+", l.bvadd(&r)),
                ("sub", "-", l.bvsub(&r)),
                ("mul", "*", l.bvmul(&r)),
                ("div", "/", l.bvsdiv(&r)),
                ("rem", "%", l.bvsrem(&r)),
            ] {
                let bits = wide.extract(width - 1, 0);
                let canonical = extend(&bits, signed, 32).concat(&tag);
                let overflow = if matches!(method, "div" | "rem") {
                    Bool::or(&[
                        r.eq(word(0)),
                        Bool::and(&[
                            Bool::from_bool(signed),
                            l.eq(BV::from_i64(-(1i64 << (width - 1)), 64)),
                            r.eq(word(u64::MAX)),
                        ]),
                    ])
                } else {
                    // Compare a full, exact product or sum with its
                    // truncated and re-extended representation.
                    wide.ne(extend(&bits, signed, 64))
                };
                for mode in [Mode::Strict, Mode::Checked, Mode::Wrapping] {
                    let (body, word, trap) = match mode {
                        Mode::Strict => (
                            format!("(a {operator} b) as {carrier}"),
                            canonical.clone(),
                            Bool::or(&[bad.clone(), overflow.clone()]),
                        ),
                        Mode::Checked => (
                            format!("a.checked_{method}(b).map(|n| n as {carrier})"),
                            overflow.ite(&word(2), &canonical),
                            bad.clone(),
                        ),
                        Mode::Wrapping => {
                            let trap = if matches!(method, "div" | "rem") {
                                Bool::or(&[bad.clone(), r.eq(word(0))])
                            } else {
                                bad.clone()
                            };
                            (
                                format!("a.wrapping_{method}(b) as {carrier}"),
                                canonical.clone(),
                                trap,
                            )
                        }
                    };
                    let ret = if matches!(mode, Mode::Checked) {
                        format!("Option<{carrier}>")
                    } else {
                        carrier.to_owned()
                    };
                    prove(
                        &format!("{ty} {method} {mode:?}"),
                        &compile(&input, &ret, &format!("{locals} {body}")),
                        &[x.clone(), y.clone()],
                        Outcome { word, trap },
                    );
                }
            }
            for (method, rotated) in [
                ("rotate_left", a.bvrotl(&b)),
                ("rotate_right", a.bvrotr(&b)),
            ] {
                let body = format!("(a as {ty}).{method}(b as u32) as {carrier}");
                prove(
                    &format!("{ty} {method}"),
                    &compile(&input, carrier, &body),
                    &[x.clone(), y.clone()],
                    Outcome {
                        word: extend(&rotated, signed, 32).concat(&tag),
                        trap: bad.clone(),
                    },
                );
            }
        }
    }
}

// Use the Rust standard library to specify the complete finite truth
// table. Every high word, the ABI minor bits and the tag remain symbolic.
#[test]
fn byte_logic_matches_the_rust_standard_library() {
    let x = BV::new_const("x", 64);
    let byte = x.extract(39, 32);
    let bit = |n: u8| byte.eq(BV::from_u64(n.into(), 8));
    let bad = x.extract(31, 0).ne(u32v(4));
    let check = |expression: &str, ret: &str, expected: BV| {
        prove(
            expression,
            &compile("n:u32", ret, &format!("let x = n as u8; {expression}")),
            std::slice::from_ref(&x),
            Outcome {
                word: expected,
                trap: bad.clone(),
            },
        );
    };
    type Predicate = fn(&u8) -> bool;
    let predicates: [(&str, Predicate); 11] = [
        ("is_ascii", u8::is_ascii),
        ("is_ascii_lowercase", u8::is_ascii_lowercase),
        ("is_ascii_uppercase", u8::is_ascii_uppercase),
        ("is_ascii_alphabetic", u8::is_ascii_alphabetic),
        ("is_ascii_alphanumeric", u8::is_ascii_alphanumeric),
        ("is_ascii_digit", u8::is_ascii_digit),
        ("is_ascii_hexdigit", u8::is_ascii_hexdigit),
        ("is_ascii_graphic", u8::is_ascii_graphic),
        ("is_ascii_punctuation", u8::is_ascii_punctuation),
        ("is_ascii_control", u8::is_ascii_control),
        ("is_ascii_whitespace", u8::is_ascii_whitespace),
    ];
    for (method, predicate) in predicates {
        let members = (0..=u8::MAX).filter(predicate).map(bit).collect::<Vec<_>>();
        check(
            &format!("x.{method}()"),
            "bool",
            flag(Bool::or(&members), 64),
        );
    }
    for upper in [true, false] {
        let mut expected = byte.clone();
        for n in 0..=u8::MAX {
            let mapped = if upper {
                n.to_ascii_uppercase()
            } else {
                n.to_ascii_lowercase()
            };
            if n != mapped {
                expected = bit(n).ite(&BV::from_u64(mapped.into(), 8), &expected);
            }
        }
        check(
            if upper {
                "x.to_ascii_uppercase() as u32"
            } else {
                "x.to_ascii_lowercase() as u32"
            },
            "u32",
            expected.zero_ext(24).concat(u32v(4)),
        );
    }
    // Every escape has at most four bytes. Include the first absent
    // position so a spurious extra output is observable.
    for i in 0..=4 {
        let mut expected = word(2);
        for n in 0..=u8::MAX {
            if let Some(ch) = n.escape_ascii().nth(i) {
                expected = bit(n).ite(&u32v(ch.into()).concat(u32v(4)), &expected);
            }
        }
        check(
            &format!("x.escape_ascii().nth({i}).map(|b| b as u32)"),
            "Option<u32>",
            expected,
        );
    }
}

#[test]
fn a_checked_narrow_payload_needs_only_one_alignment_and_one_range_guard() {
    // The word might come from a product or a power. No high bits or
    // tag bits are assumed to be clear here.
    let raw = BV::new_const("small_intermediate", 64);
    for bits in [8u32, 16] {
        let signed = raw.extract(bits - 1, 0).sign_ext(64 - bits);
        let biased = raw.bvadd(word(1u64 << (bits - 1)));
        let fits = biased.bvult(word(1u64 << bits));
        unsat(
            "narrow signed bias covers exactly the signed interval",
            fits.xor(raw.eq(&signed)),
        );
        let top = raw.bvshl(word(u64::from(64 - bits)));
        let back = word(u64::from(32 - bits));
        let signed_low = raw.extract(31 + bits, 32).sign_ext(32 - bits);
        let cast = raw
            .bvshl(&back)
            .bvashr(word(u64::from(64 - bits)))
            .bvshl(word(32));
        unsat(
            "signed cast discards the input tag and unselected payload bits",
            cast.ne(signed_low.concat(u32v(0))),
        );
        for negative in [false, true] {
            let expected = extend(&raw.extract(bits - 1, 0), negative, 32);
            let shift = if negative {
                top.bvashr(&back)
            } else {
                top.bvlshr(&back)
            };
            let ok = if negative {
                fits.clone()
            } else {
                raw.bvult(word(1u64 << bits))
            };
            let code = u32v(if negative { 5 } else { 4 });
            let retag = |x: BV| x.bvor(code.zero_ext(32));
            let result = expected.concat(&code);
            unsat(
                "a checked result can skip a second truncation",
                Bool::or(&[
                    retag(shift).ne(&result),
                    Bool::and(&[ok, retag(raw.bvshl(word(32))).ne(result)]),
                ]),
            );
        }
    }
    let y = BV::new_const("second_operand", 64);
    let [x, y] = [raw, y].map(|v| v.extract(63, 32).zero_ext(32));
    let diff = x.bvsub(&y);
    unsat(
        "u32 subtraction can only overflow below its lower bound",
        Bool::or(&[
            diff.bvslt(word(0)).xor(x.bvult(&y)),
            diff.bvslt(word(0)).xor(diff.bvugt(word(u32::MAX.into()))),
        ]),
    );
}
