//! Rust FromStr for validated local UTF-8. An invalid digit takes
//! precedence over overflow at the same position, even if a wrapped
//! candidate has already been computed. The accumulator is unsigned even when
//! parsing a negative value. This admits the magnitude of signed MIN.
use super::*;
mod radix;
use radix::Radix;

const EMPTY: u32 = 1;
const INVALID: u32 = 2;
const POSITIVE: u32 = 3;
const NEGATIVE: u32 = 4;
const ZERO: u32 = 5;

fn success(value: Expr, target: &Ty) -> Expr {
    outcomes::wrap(value, target)
}
fn failure(code: Expr, target: &Ty) -> Expr {
    let err = outcomes::parts(target)
        .and_then(|(_, err)| err)
        .expect("a parsing result carries its parser's error type");
    outcomes::absent(Some(code.array_view(err.clone())), target)
}

fn exact(input: &Expr, text: &[u8]) -> Expr {
    let mut ok = flag(true);
    for (i, &b) in text.iter().enumerate().rev() {
        let byte = byte_at(input, num(i as u32));
        ok = both(compare("==", byte, num(b as u32)), ok);
    }
    both(
        compare("==", arrays::len(input), num(text.len() as u32)),
        ok,
    )
}

fn boolean(scope: &mut Scope<'_>, input: &Expr, target: &Ty, code: &mut Code) -> Expr {
    let yes = scope.save(exact(input, b"true"), code);
    select(
        select(yes.clone(), flag(true), exact(input, b"false")),
        success(yes, target),
        failure(num(0), target),
    )
}

fn character(scope: &mut Scope<'_>, input: &Expr, target: &Ty, code: &mut Code) -> Expr {
    let len = scope.save(arrays::len(input), code);
    let mut body = vec![];
    let (scalar, next) = decode(scope, input, num(0), &mut body);
    let single = select(
        compare("==", next, len.clone()),
        success(scalar, target),
        failure(num(1), target),
    );
    select(
        compare("==", len, num(0)),
        failure(num(0), target),
        numbers::prefix(body, single),
    )
}

impl Scope<'_> {
    fn parsed_argument(&self, params: &syn::AngleBracketedGenericArguments) -> Res<Ty> {
        let args = params.args.iter().collect::<Vec<_>>();
        let [syn::GenericArgument::Type(ty)] = args.as_slice() else {
            return Err("parse expects one destination type".into());
        };
        self.local_type(ty)
    }

    pub(in super::super) fn int_kind(key: &str) -> Option<Expr> {
        Some(
            num(match key {
                "IntErrorKind::Empty" => EMPTY,
                "IntErrorKind::InvalidDigit" => INVALID,
                "IntErrorKind::PosOverflow" => POSITIVE,
                "IntErrorKind::NegOverflow" => NEGATIVE,
                "IntErrorKind::Zero" => ZERO,
                _ => return None,
            })
            .array_view(Ty::IntErrorKind),
        )
    }

    pub(in super::super) fn parse_radix(&mut self, t: &Ty, source: &E, base: &E) -> Res<Expr> {
        let input = self.expr(source, None)?;
        let base = self.expression(base, Some(&Ty::U32))?;
        self.inference.constrain(&base, &Ty::U32);
        if base.ty != Ty::U32 {
            return Err("an integer radix must be u32".into());
        }
        let radix = if let [Step::Call(Call {
            op: Op::Literal(n), ..
        })] = base.code.as_slice()
        {
            let n = n.parse::<u32>().unwrap();
            if !(2..=36).contains(&n) {
                return Err("the radix must be in 2..=36".into());
            }
            Radix::Known(n)
        } else {
            Radix::Runtime(base)
        };
        self.parse_at(input, t, radix)
    }

    pub(in super::super) fn parse_text(&mut self, recv: Expr, hint: Option<&Ty>) -> Res<Expr> {
        let destination = match hint {
            Some(Ty::LocalResult(ok, _)) => ok.as_ref(),
            Some(t) => t,
            None => return Err("specify the parsed type, e.g. text.parse::<u32>()".into()),
        };
        self.parse_at(recv, destination, Radix::Known(10))
    }

    fn parse_at(&mut self, recv: Expr, destination: &Ty, radix: Radix) -> Res<Expr> {
        let recv = owned_text::view(recv);
        let target = destination.parse_result().ok_or(
            "parse expects a Rust primitive integer, NonZero, bool, char or alloc::string::String",
        )?;
        if !matches!(recv.ty, Ty::Text(_)) {
            return Err("parse needs a string literal or local str. Validate bytes using str::from_utf8 first".into());
        }
        if *destination == Ty::OwnedText {
            // The input is already UTF-8. Parsing always yields an owned
            // copy and its Result error is core::convert::Infallible.
            return Ok(success(recv.array_view(Ty::OwnedText), &target));
        }
        if let (
            Radix::Known(base),
            [Step::Call(Call {
                op: Op::Data(bytes),
                ..
            }), Step::Call(Call {
                op: Op::Representation,
                ..
            })],
        ) = (&radix, recv.code.as_slice())
        {
            let text = std::str::from_utf8(bytes).unwrap();
            return Ok(match destination {
                Ty::Bool => match text.parse::<bool>() {
                    Ok(b) => success(flag(b), &target),
                    Err(_) => failure(num(0), &target),
                },
                Ty::Char => match text.parse::<char>() {
                    Ok(c) => success(chars::literal(c), &target),
                    Err(_) => failure(num(u32::from(!text.is_empty())), &target),
                },
                _ => radix::literal_number(text, destination, *base, &target),
            });
        }
        let mut code = vec![];
        let input = self.save(data(recv)?, &mut code);
        let value = match destination {
            Ty::Bool => boolean(self, &input, &target, &mut code),
            Ty::Char => character(self, &input, &target, &mut code),
            _ => radix::integer(self, &input, destination, &target, radix, &mut code)?,
        };
        Ok(numbers::prefix(code, value))
    }

    pub(in super::super) fn explicit_parse(
        &mut self,
        m: &syn::ExprMethodCall,
    ) -> Res<Option<Expr>> {
        if m.method != "parse" {
            return Ok(None);
        }
        let Some(params) = &m.turbofish else {
            return Ok(None);
        };
        count("parse", m.args.len(), 0)?;
        let t = self.parsed_argument(params)?;
        let value = self.expr(&m.receiver, None)?;
        self.parse_text(value, Some(&t)).map(Some)
    }
}

enum Parser {
    Text(Option<Ty>),
    Kind,
}

impl Scope<'_> {
    fn parse_member(&self, expr: &E) -> Res<Option<Parser>> {
        let E::Path(p) = expr else { return Ok(None) };
        if types::alloc_string(&p.path)
            && p.path.segments.len() == 4
            && p.path.segments[3].ident == "from_str"
            && p.path.segments[3].arguments.is_none()
        {
            return Ok(Some(Parser::Text(Some(Ty::OwnedText))));
        }
        if p.path.segments.len() != 2 {
            return Ok(None);
        }
        let id = p.path.segments[0].ident.to_string();
        let member = &p.path.segments[1];
        if id == "ParseIntError" && member.ident == "kind" && member.arguments.is_none() {
            return Ok(Some(Parser::Kind));
        }
        if id == "str" && member.ident == "parse" {
            let item = match &member.arguments {
                syn::PathArguments::AngleBracketed(params) => Some(self.parsed_argument(params)?),
                _ => None,
            };
            return Ok(Some(Parser::Text(item)));
        }
        if member.ident != "from_str" || !member.arguments.is_none() {
            return Ok(None);
        }
        let target = if id == "FromStr" {
            p.qself
                .as_ref()
                .map(|q| self.local_type(&q.ty))
                .transpose()?
        } else {
            let Some(ty) = self
                .local_type(&conversions::owner(&p.path))
                .ok()
                .filter(|t| t.parse_result().is_some())
            else {
                return Ok(None);
            };
            Some(ty)
        };
        Ok(Some(Parser::Text(target)))
    }

    fn parse_item(&mut self, member: Parser, input: Expr, hint: Option<&Ty>) -> Res<Expr> {
        match member {
            Parser::Kind => Ok(input
                .expect(&Ty::ParseIntError)?
                .array_view(Ty::IntErrorKind)),
            Parser::Text(t) => self.parse_text(input, t.as_ref().or(hint)),
        }
    }

    pub(in super::super) fn parse_function(
        &mut self,
        c: &syn::ExprCall,
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(member) = self.parse_member(&c.func)? else {
            return Ok(None);
        };
        count("text conversion", c.args.len(), 1)?;
        let input = self.expr(&c.args[0], None)?;
        self.parse_item(member, input, hint).map(Some)
    }

    pub(in super::super) fn parse_callback(
        &mut self,
        f: &E,
        values: &[Expr],
        references: &[usize],
        hint: Option<&Ty>,
    ) -> Res<Option<Expr>> {
        let Some(member) = self.parse_member(f)? else {
            return Ok(None);
        };
        count("text callback", values.len(), 1)?;
        if references.first().copied().unwrap_or(0) != usize::from(matches!(member, Parser::Kind)) {
            return Err("text callback has the wrong reference depth".into());
        }
        let value = self.parse_item(member, values[0].clone(), hint)?;
        match hint {
            Some(t) => value.expect(t).map(Some),
            None => Ok(Some(value)),
        }
    }
}
