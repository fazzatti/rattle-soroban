//! Private implementations of the SDK PRNG traits use the regular
//! inline helper path. Handles never become Val arguments or return values.
use super::*;
use sdk::Handle;
use specialize::Input;
use std::cell::Cell;
use std::rc::Rc;

mod endpoints;
use endpoints::Edge;
pub(in crate::soroban::frontend) use endpoints::Endpoint;

impl Helper {
    // Trait resolution has already compared the entire impl signature,
    // including the projected RangeBounds parameter. Restrict this one
    // erased argument to its exact SDK implementation and position.
    pub(in crate::soroban::frontend) fn prng_bound_item<'a>(
        body: &parse::Body,
        defs: &'a Defs,
    ) -> Res<Option<&'a syn::Type>> {
        let Some(owner) = body.associated.as_ref() else {
            return Ok(None);
        };
        if !defs.names.sdk_implementation("GenRange", owner)
            || defs
                .inherent
                .get("gen_range")
                .and_then(|all| all.get(owner))
                .is_none_or(|method| body.sig.ident != method.key.as_str())
        {
            return Ok(None);
        }
        let ty = defs
            .names
            .associated
            .get(&("GenRange".to_owned(), owner.clone()))
            .and_then(|associated| associated.get("RangeBound"))
            .ok_or("missing GenRange::RangeBound")?;
        // The declaration may say RangeBound = T. In that case its
        // concrete type is known only when specializing the owner.
        if body.sig.generics.params.is_empty() {
            Self::prng_item_type(ty, defs, None)?;
        }
        Ok(Some(ty))
    }

    pub(in crate::soroban::frontend) fn prng_item_type(
        ty: &syn::Type,
        defs: &Defs,
        parameters: Option<&generic::Parameters>,
    ) -> Res<Ty> {
        let item = match parameters {
            Some(p) => p
                .argument(ty, defs)
                .ok_or("specify the GenRange owner and its RangeBound type")?,
            None => defs.names.parse(ty)?,
        };
        if !item.primitive()
            || defs.names.pointer_annotation(ty)
            || matches!(ty, syn::Type::Reference(_))
        {
            return Err("GenRange needs a fixed-width primitive integer RangeBound".into());
        }
        Ok(item)
    }
}

impl<'a> Scope<'a> {
    pub(in crate::soroban::frontend) fn shuffle_clone(&self, ty: &Ty) -> bool {
        ty.data_name().is_some_and(|owner| {
            self.defs.names.record_clones.contains(owner)
                && self.defs.names.sdk_implementation("Shuffle", owner)
        })
    }

    pub(in crate::soroban::frontend) fn is_local_prng(&self, ty: &Ty, tr: &str) -> bool {
        ty.data_name()
            .is_some_and(|owner| self.defs.names.sdk_implementation(tr, owner))
            || (tr == "ToShuffled" && self.shuffle_clone(ty))
    }

    pub(super) fn random_impl(&self, ty: &Ty, id: &str) -> Res<&'a str> {
        let tr = trait_calls::trait_for(id).unwrap();
        let invalid = || format!("expected an SDK {tr} implementation for {ty:?}");
        let owner = ty.data_name().ok_or_else(invalid)?;
        let method = self
            .defs
            .inherent
            .get(id)
            .and_then(|methods| methods.get(owner))
            .filter(|m| {
                self.defs.names.sdk_implementation(tr, owner)
                    && m.trait_name.as_deref() == Some(tr)
                    && (self.defs.helpers.contains_key(&m.key)
                        || self.defs.templates.contains_key(&m.key))
            })
            .ok_or_else(invalid)?;
        Ok(&method.key)
    }

    // A generator returns Self, so its precise result fixes every
    // owner parameter before the captured range or length is evaluated.
    pub(super) fn random_generator(&mut self, owner: &Ty, id: &str, args: Args) -> Res<Expr> {
        let key = self.random_impl(owner, id)?;
        if self.defs.templates.contains_key(key) {
            let inputs = args.into_iter().map(Input::Source).collect::<Vec<_>>();
            return self.generic_call(key, None, None, &inputs, Some(owner));
        }
        self.helper(key, args)
    }

    // A mutating receiver must remain a place when the method has a
    // generic owner. In particular, a blanket to_shuffled writes to its
    // reserved copy, whereas Prng::shuffle writes to its actual caller.
    pub(super) fn random_receiver(
        &mut self,
        id: &str,
        place: Option<borrows::Place>,
        value: Expr,
        prng: &E,
    ) -> Res<Expr> {
        let key = self.random_impl(&value.ty, id)?;
        if self.defs.templates.contains_key(key) {
            let receiver = match &place {
                Some(dst) => Input::Receiver(dst, &value),
                None => Input::Value(&value),
            };
            return self.generic_call(key, None, None, &[receiver, Input::Source(prng)], None);
        }
        self.apply_helper(key, vec![prng], Some((place, value)))
    }

    pub(in crate::soroban::frontend) fn local_shuffled(
        &mut self,
        value: Expr,
        prng: &E,
    ) -> Res<Expr> {
        if !self.shuffle_clone(&value.ty) {
            return self.random_receiver("to_shuffled", None, value, prng);
        }
        // soroban-sdk blanket impl for Shuffle + Clone. A derived
        // Clone copies the immutable record. Apply all writes to the
        // copy alone and return its final snapshot.
        let mut code = vec![];
        let place = borrows::Place::whole(self.locals.len() as u32);
        let copy = self.save(value, &mut code);
        let result = self.random_receiver("shuffle", Some(place), copy.clone(), prng)?;
        code.extend(result.code);
        code.push(Step::Drop);
        Ok(pattern::append(code, copy))
    }
}

// A generic `impl RangeBounds<T>` argument owns both captured endpoints.
// Capturing it performs no endpoint arithmetic or random draw. An impl
// can inspect or ignore an empty range without trapping. The inclusive
// u64 shifts belong to the SDK's u64 implementation alone.
#[derive(Clone)]
pub(in crate::soroban::frontend) struct Bounds {
    item: Ty,
    start: Option<Edge>,
    end: Option<Edge>,
    moved: Cell<bool>,
}

impl Bounds {
    pub(in crate::soroban::frontend) fn new(
        item: Ty,
        start: Option<(Expr, bool)>,
        end: Option<(Expr, bool)>,
        exhausted: Option<Expr>,
    ) -> Self {
        Self {
            item,
            start: start.map(|(x, inclusive)| Edge::new(x, inclusive, None)),
            end: end.map(|(x, inclusive)| Edge::new(x, inclusive, exhausted)),
            moved: Cell::new(false),
        }
    }

    pub(in crate::soroban::frontend) fn take(&self) -> Res<Self> {
        if self.moved.replace(true) {
            return Err("the GenRange argument has already been moved".into());
        }
        Ok(Self {
            moved: Cell::new(false),
            ..self.clone()
        })
    }

    pub(super) fn for_draw(&self) -> Res<(Expr, Expr)> {
        if self.item != Ty::U64 {
            return Err("gen_range expects u64 endpoints".into());
        }
        let bounds = self.take()?;
        // The stored endpoints already have the same primitive type.
        // Keep a checked u64 add/sub in the selected arm. Constructing
        // this expression does not perform the adjustment at compile time.
        let adjust = |bound: Option<Edge>, shift: &str, fallback: u64| match bound {
            Some(edge) => edge.select(|n, included| {
                if included {
                    n
                } else {
                    Expr::call(
                        Op::Arithmetic(shift.into()),
                        vec![n, Expr::literal(Ty::U64, 1)],
                        Ty::U64,
                    )
                }
            }),
            None => Expr::literal(Ty::U64, fallback),
        };
        Ok((
            adjust(bounds.start, "+", 0u64),
            adjust(bounds.end, "-", u64::MAX),
        ))
    }
}

impl Scope<'_> {
    // Rust ranges use one endpoint type. A u8 is not a u32 here even
    // though Soroban can transparently widen the byte on its wire.
    fn range_operand(&mut self, arg: &E, item: &Ty) -> Res<Expr> {
        let value = self.expression(arg, Some(item))?;
        self.inference.constrain(&value, item);
        if value.ty != *item || self.pointer_endpoint(arg) {
            return Err(format!("GenRange expects {item:?} endpoints"));
        }
        Ok(value)
    }

    pub(in crate::soroban::frontend) fn prng_bounds(
        &mut self,
        arg: &E,
        item: &Ty,
        code: &mut Code,
    ) -> Res<Handle> {
        let arg = borrows::strip(arg);
        if matches!(arg, E::Reference(_)) {
            return Err("pass the GenRange argument by value".into());
        }
        let literal = match arg {
            E::Tuple(pair) => {
                if let Some(view) = self.projected_pair(pair, item, code)? {
                    return Ok(Handle::PrngRange(Rc::new(view)));
                }
                Some(self.bound_pair(pair, item, None)?)
            }
            E::Range(r) => Some([
                r.start.as_deref().map(|lo| (lo, true)),
                r.end
                    .as_deref()
                    .map(|hi| (hi, matches!(r.limits, syn::RangeLimits::Closed(_)))),
            ]),
            _ => None,
        };
        let value = if let Some(Handle::PrngRange(bounds)) = self.handle(arg) {
            if bounds.item != *item {
                return Err("wrong GenRange endpoint type".into());
            }
            bounds.take()?
        } else if let Some([lo, hi]) = literal {
            let mut save = |bound: Option<(&E, bool)>| -> Res<Option<(Expr, bool)>> {
                match bound {
                    Some((e, inc)) => {
                        let n = self.range_operand(e, item)?;
                        Ok(Some((self.save(n, code), inc)))
                    }
                    None => Ok(None),
                }
            };
            Bounds::new(item.clone(), save(lo)?, save(hi)?, None)
        } else {
            self.prng_span(arg, item, code)?
        };
        Ok(Handle::PrngRange(Rc::new(value)))
    }

    pub(in crate::soroban::frontend) fn prng_contains(
        &mut self,
        m: &syn::ExprMethodCall,
        r: &Bounds,
    ) -> Res<Expr> {
        if r.moved.get() {
            return Err("the GenRange argument has already been moved".into());
        }
        count("contains", m.args.len(), 1)?;
        if self.reference_depth(&m.args[0]) != 1 || m.turbofish.is_some() {
            return Err("GenRange contains expects a shared endpoint reference".into());
        }
        let mut code = vec![];
        let item = self.range_operand(events::operand(&m.args[0]).0, &r.item)?;
        let x = self.save(item, &mut code);
        let flag = |b| Expr::literal(Ty::Bool, b);
        // Unlike general Rust ranges, GenRange has one fixed-width
        // integer type, checked when capturing each bound and the item.
        let compare = |lo: Expr, hi: Expr, inclusive: bool| {
            debug_assert!(lo.ty.primitive() && lo.ty == hi.ty);
            let op = if inclusive { "<=" } else { "<" };
            Expr::call(Op::Arithmetic(op.into()), vec![lo, hi], Ty::Bool)
        };
        let lower = match &r.start {
            Some(edge) => edge.select(|lo, inc| compare(lo, x.clone(), inc)),
            None => flag(1),
        };
        let upper = match &r.end {
            Some(edge) => edge.select(|hi, inc| compare(x.clone(), hi, inc)),
            None => flag(1),
        };
        Ok(pattern::append(code, expr::select(lower, upper, flag(0))))
    }
}
