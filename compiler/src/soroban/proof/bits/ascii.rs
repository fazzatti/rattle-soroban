//! Integer specifications of the ASCII sets, independent of the backend's
//! byte masks, unsigned subtractions and conditional bit toggles.
use super::*;

fn within(x: &Int, first: u8, last: u8) -> Bool {
    Bool::and(&[x.ge(u32::from(first)), x.le(u32::from(last))])
}

fn letters(x: &Int, last: u8) -> Bool {
    Bool::or(&[
        within(x, b'A', last.to_ascii_uppercase()),
        within(x, b'a', last),
    ])
}

fn lower(x: &Int) -> Int {
    within(x, b'A', b'Z').ite(&(x + Int::from(32)), x)
}

pub(super) fn evaluate(op: AsciiOp, args: &[Value], out: &Ty) -> Value {
    use AsciiOp::*;
    let x = &args[0].raw.modulo(256).simplify();
    let word = |n: Int| Value::atom(out.clone(), n.simplify());
    let predicate = match op {
        IsAscii => x.lt(128),
        IsLowercase => within(x, b'a', b'z'),
        IsUppercase => within(x, b'A', b'Z'),
        IsAlphabetic => letters(x, b'z'),
        IsAlphanumeric => Bool::or(&[letters(x, b'z'), within(x, b'0', b'9')]),
        IsDigit => within(x, b'0', b'9'),
        IsHexDigit => Bool::or(&[letters(x, b'f'), within(x, b'0', b'9')]),
        IsGraphic => within(x, b'!', b'~'),
        IsPunctuation => Bool::or(&[
            within(x, b'!', b'/'),
            within(x, b':', b'@'),
            within(x, b'[', b'\x60'),
            within(x, b'{', b'~'),
        ]),
        IsControl => Bool::or(&[x.lt(32), x.eq(127)]),
        IsWhitespace => Bool::or(&[x.eq(9), x.eq(10), x.eq(12), x.eq(13), x.eq(32)]),
        ToLower => return word(lower(x)),
        ToUpper => return word(within(x, b'a', b'z').ite(&(x - Int::from(32)), x)),
        EqualIgnoreCase => lower(x).eq(lower(&args[1].raw.modulo(256))),
        EscapeWidth => {
            let short = Bool::or(&[x.eq(9), x.eq(10), x.eq(13), x.eq(34), x.eq(39), x.eq(92)]);
            let ordinary = within(x, b' ', b'~').ite(&Int::from(1), &Int::from(4));
            return word(short.ite(&Int::from(2), &ordinary));
        }
    };
    Value::boolean(predicate.simplify())
}
