//! Contract-level, proof-only laws. Resolve them once, after SDK storage
//! inference has unified all typed and raw accesses to each ledger family.
use super::*;
use frontend::path;
use quote::ToTokens;
use syn::{BinOp, Expr as E};

// A restricted language keeps induction and the empty-ledger base case
// decidable. A new pattern must have an explicit preservation rule.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Law {
    Supply {
        total: String,
        balances: String,
    },
    Fixed {
        balances: String,
        burn: String,
        field: usize,
        issued: i128,
    },
    Bounds {
        value: String,
        upper: Option<String>,
    },
    Enumeration(Box<[String; 8]>),
    Paired {
        amount: String,
        deadline: String,
    },
}

pub(super) struct Claim {
    pub line: usize,
    pub text: String,
    pub law: Law,
}

fn slot(defs: &Defs, term: &E, keys: &[Ty], value: Ty) -> Res<String> {
    let name = path(term)?;
    let mut candidates = defs.storage.iter().filter(|(id, info)| match &info.layout {
        KeyLayout::Declared => **id == name,
        KeyLayout::Tagged(tag) | KeyLayout::Symbol(tag) => *tag == name,
        _ => false,
    });
    if let Some((key, s)) = candidates.next() {
        if candidates.next().is_none()
            && s.keys == keys
            && s.value == value
            && (s.domain == 1 || s.domain == 2)
        {
            return Ok(key.clone());
        }
    }
    Err(format!("expected unambiguous persistent or instance storage {name} with keys {keys:?} and value {value:?}"))
}

fn amount(defs: &Defs, table: &E) -> Res<String> {
    slot(defs, table, &[Ty::Address], Ty::I128)
}

fn one<'a>(e: &'a E, function: &str) -> Res<&'a E> {
    if let E::Call(call) = e {
        if path(&call.func)? == function && call.args.len() == 1 {
            return Ok(&call.args[0]);
        }
    }
    Err(format!("expected {function}(name)"))
}

fn total(defs: &Defs, equation: &syn::ExprBinary) -> Res<Law> {
    if let E::Binary(sum) = &*equation.left {
        if !matches!(sum.op, BinOp::Add(_)) {
            return Err("use sum(table) + burned(event) == ISSUANCE".into());
        }
        let balances = amount(defs, one(&sum.left, "sum")?)?;
        let burn = path(one(&sum.right, "burned")?)?;
        let field = defs
            .events
            .get(&burn)
            .and_then(|e| {
                e.fields
                    .iter()
                    .position(|(field, ty)| field == "amount" && *ty == Ty::I128)
            })
            .ok_or("burned needs a contract event with an i128 amount field")?;
        let issued = match defs.constants.get(&path(&equation.right)?) {
            Some((
                Ty::I128,
                E::Lit(syn::ExprLit {
                    lit: syn::Lit::Int(n),
                    ..
                }),
            )) => n.base10_parse::<i128>().ok(),
            _ => None,
        }
        .ok_or("issuance must be a nonnegative i128 literal constant")?;
        Ok(Law::Fixed {
            balances,
            burn,
            field,
            issued,
        })
    } else {
        Ok(Law::Supply {
            total: slot(defs, &equation.left, &[], Ty::I128)?,
            balances: amount(defs, one(&equation.right, "sum")?)?,
        })
    }
}

fn bounds(defs: &Defs, f: &syn::ExprForLoop) -> Res<Law> {
    let syn::Pat::Ident(binding) = &*f.pat else {
        return Err("bind one address in keys(table)".into());
    };
    let table = one(&f.expr, "keys")?;
    let value = amount(defs, table)?;
    let invalid = "use table[owner] >= 0, optionally followed by && table[owner] <= upper[owner]";
    let [syn::Stmt::Expr(E::Binary(test), None)] = f.body.stmts.as_slice() else {
        return Err(invalid.into());
    };
    let entry = |e: &E| {
        if let E::Index(index) = e {
            if binding.ident == path(&index.index)? {
                return amount(defs, &index.expr);
            }
        }
        Err("index every invariant table by the bound address".into())
    };
    let (minimum, upper) = if matches!(test.op, BinOp::And(_)) {
        let (E::Binary(lo), E::Binary(hi)) = (&*test.left, &*test.right) else {
            return Err(invalid.into());
        };
        if !matches!(hi.op, BinOp::Le(_)) || entry(&hi.left)? != value {
            return Err(invalid.into());
        }
        (lo, Some(entry(&hi.right)?))
    } else {
        (test, None)
    };
    if f.label.is_some()
        || !f.attrs.is_empty()
        || binding.subpat.is_some()
        || binding.by_ref.is_some()
        || binding.mutability.is_some()
        || !matches!(minimum.op, BinOp::Ge(_))
        || entry(&minimum.left)? != value
        || minimum.right.to_token_stream().to_string() != "0"
        || upper.as_ref() == Some(&value)
    {
        return Err(invalid.into());
    }
    Ok(Law::Bounds { value, upper })
}

fn enumerable(defs: &Defs, call: &syn::ExprCall) -> Res<Law> {
    let args = &call.args;
    let law = path(&call.func)?;
    if law == "rattle::proof::grant::paired" && args.len() == 2 {
        let pair = [Ty::Tuple(vec![Ty::Address, Ty::Address])];
        return Ok(Law::Paired {
            amount: slot(defs, &args[0], &pair, Ty::I128)?,
            deadline: slot(defs, &args[1], &pair, Ty::U32)?,
        });
    }
    if law != "rattle::proof::nft::enumerated" || args.len() != 8 {
        return Err("use nft::enumerated(Owner, Count, Index, Tokens, GlobalIndex, GlobalTokens, Supply, Next)".into());
    }
    use Ty::*;
    let tables = [
        slot(defs, &args[0], &[U32], Address)?,
        slot(defs, &args[1], &[Address], U32)?,
        slot(defs, &args[2], &[U32], U32)?,
        slot(defs, &args[3], &[Tuple(vec![Address, U32])], U32)?,
        slot(defs, &args[4], &[U32], U32)?,
        slot(defs, &args[5], &[U32], U32)?,
        slot(defs, &args[6], &[], U32)?,
        slot(defs, &args[7], &[], U32)?,
    ];
    if tables.iter().collect::<BTreeSet<_>>().len() != tables.len() {
        return Err("enumeration requires eight distinct storage bindings".into());
    }
    Ok(Law::Enumeration(Box::new(tables)))
}

pub(super) fn check(defs: &Defs) -> Res<Vec<Claim>> {
    let mut claims = vec![];
    for (name, terms) in &defs.invariant_declarations {
        let line = name.span().start().line;
        if !defs
            .functions
            .get("__constructor")
            .is_some_and(|s| s.public)
        {
            return Err(
                "an invariant requires a public __constructor to establish the base case".into(),
            );
        }
        let law = match terms.as_slice() {
            [E::Binary(b)] if matches!(b.op, BinOp::Eq(_)) => total(defs, b),
            [E::ForLoop(f)] => bounds(defs, f),
            [E::Call(c)] => enumerable(defs, c),
            _ => {
                Err("expected a supply equation, a keys(table) bound or an enumeration law".into())
            }
        }
        .map_err(|e| format!("line {line}: invariant: {e}"))?;
        if claims.iter().any(|prior: &Claim| prior.law == law) {
            return Err(format!("line {line}: duplicate contract invariant"));
        }
        claims.push(Claim {
            line,
            text: terms[0].to_token_stream().to_string(),
            law,
        });
    }
    Ok(claims)
}
