//! Infer the type of an integer binding or an empty collection from
//! later uses. Retrying the enclosing function preserves arithmetic,
//! collection representations and the order of effects.
use super::*;

type Site = (usize, usize, String);

#[derive(Clone, Default)]
pub(super) struct Inference {
    bindings: BTreeMap<u32, Site>,
    hints: BTreeMap<Site, Ty>,
    again: bool,
    pub(super) untyped_vector: bool,
    pub(super) untyped_tree: bool,
    pub(super) untyped_sdk: bool,
}

pub(super) fn flexible(e: &E) -> bool {
    fn tail(b: &syn::Block) -> bool {
        matches!(b.stmts.last(),Some(syn::Stmt::Expr(t,None)) if flexible(t))
    }
    match e {
        E::Lit(syn::ExprLit {
            lit: syn::Lit::Int(n),
            ..
        }) => n.suffix().is_empty(),
        E::Unary(u) => flexible(&u.expr),
        E::Paren(p) => flexible(&p.expr),
        E::Block(b) => tail(&b.block),
        E::Binary(b) => flexible(&b.left) && flexible(&b.right),
        E::If(i) => {
            tail(&i.then_branch)
                && i.else_branch
                    .as_ref()
                    .is_some_and(|(_, other)| flexible(other))
        }
        E::Match(m) => m.arms.iter().all(|arm| flexible(&arm.body)),
        _ => false,
    }
}

impl Inference {
    pub(super) fn retry(&mut self) -> bool {
        self.bindings.clear();
        if self.again {
            self.untyped_vector = false;
            self.untyped_tree = false;
            self.untyped_sdk = false;
        }
        std::mem::take(&mut self.again)
    }

    pub(super) fn binding(&self, pat: &syn::Pat, init: &E) -> Option<(Site, Option<Ty>)> {
        if !flexible(init)
            && !word_ops::bare(init)
            && !nonzero::bare(init)
            && !heap::unknown(init)
            && !trees::unknown(init)
        {
            return None;
        }
        self.site(pat)
    }

    pub(super) fn site(&self, pat: &syn::Pat) -> Option<(Site, Option<Ty>)> {
        let syn::Pat::Ident(id) = pat else {
            return None;
        };
        let p = id.ident.span().start();
        let key = (p.line, p.column, id.ident.to_string());
        let prior = self.hints.get(&key).cloned();
        Some((key, prior))
    }

    pub(super) fn record(&mut self, slot: u32, site: Site, ty: &Ty) {
        self.untyped_vector |= matches!(
            ty,
            Ty::HeapVec(_) | Ty::HeapDeque(_) | Ty::HeapList(_) | Ty::BinaryHeap(_)
        );
        self.untyped_tree |= matches!(ty, Ty::HeapMap(..) | Ty::HeapSet(_));
        self.untyped_sdk |= matches!(ty, Ty::Vec(_) | Ty::Map(..));
        self.bindings.insert(slot, site);
    }

    // A saved copy has an independent value but the same inferred type.
    pub(super) fn copy_binding(&mut self, from: u32, to: u32) {
        if let Some(site) = self.bindings.get(&from).cloned() {
            self.bindings.insert(to, site);
        }
    }

    pub(super) fn constrain(&mut self, v: &Expr, ty: &Ty) {
        let collection = matches!(
            (&v.ty, ty),
            (Ty::Vec(_), Ty::Vec(_))
                | (Ty::Map(..), Ty::Map(..))
                | (Ty::HeapVec(_), Ty::HeapVec(_))
                | (Ty::HeapDeque(_), Ty::HeapDeque(_))
                | (Ty::HeapList(_), Ty::HeapList(_))
                | (Ty::BinaryHeap(_), Ty::BinaryHeap(_))
                | (Ty::HeapMap(..), Ty::HeapMap(..))
                | (Ty::HeapSet(_), Ty::HeapSet(_))
        );
        let word = matches!(
            (&v.ty, ty),
            (Ty::Wrapping(_), Ty::Wrapping(_))
                | (Ty::Saturating(_), Ty::Saturating(_))
                | (Ty::NonZero(_), Ty::NonZero(_))
        );
        if (!collection && (v.ty == *ty || !(word || ty.primitive() && v.ty.primitive())))
            || self.hints.len() >= 64
        {
            return;
        }
        if let [Step::Get(slot)] = v.code.as_slice() {
            if let Some(key) = self.bindings.get(slot) {
                self.hints.entry(key.clone()).or_insert_with(|| ty.clone());
                self.again = true;
            }
        }
    }
}

impl Scope<'_> {
    // A seed is confined to a discarded type-checking attempt. Use an
    // ordinary SDK shape so reads such as len() can precede the insertion.
    // A later expected type or edit must supply the actual type, even Val.
    pub(super) fn empty_sdk(&self, pat: &syn::Pat, init: &E) -> Option<Ty> {
        use syn::{punctuated::Punctuated, Token};
        if self.defs.contracts.is_empty() || !matches!(pat, syn::Pat::Ident(_)) {
            return None;
        }
        let vector = match borrows::strip(init) {
            E::Call(c) => {
                let name = path(&c.func).ok()?;
                let empty =
                    |arg: &E| matches!(borrows::strip(arg), E::Array(a) if a.elems.is_empty());
                match (name.as_str(), c.args.len()) {
                    ("Vec::new", 1) if self.is_env(&c.args[0]) => true,
                    ("Map::new", 1) if self.is_env(&c.args[0]) => false,
                    ("Vec::from_array" | "Vec::from_iter" | "Map::from_array", 2)
                        if empty(&c.args[1]) && self.is_env(&c.args[0]) =>
                    {
                        name.starts_with("Vec::")
                    }
                    ("Vec::from_slice", 2)
                        if matches!(borrows::strip(&c.args[1]),E::Reference(r) if empty(&r.expr))
                            && self.is_env(&c.args[0]) =>
                    {
                        true
                    }
                    _ => return None,
                }
            }
            E::Macro(m) if m.mac.path.is_ident("vec") || m.mac.path.is_ident("map") => {
                let args = m
                    .mac
                    .parse_body_with(Punctuated::<E, Token![,]>::parse_terminated)
                    .ok()?;
                if args.len() != 1 || !self.is_env(&args[0]) {
                    return None;
                }
                m.mac.path.is_ident("vec")
            }
            _ => return None,
        };
        Some(if vector {
            Ty::Vec(Box::new(Ty::Val))
        } else {
            Ty::Map(Box::new(Ty::Val), Box::new(Ty::Val))
        })
    }

    pub(super) fn infer_sdk_update(
        &mut self,
        base: &Expr,
        m: &syn::ExprMethodCall,
        op: &str,
    ) -> Res<()> {
        let member = |s: &mut Self, e: &E| -> Res<Box<Ty>> {
            let t = s.expr(e, None)?.ty;
            Ok(Box::new(s.collection_type(&t)))
        };
        let args: Vec<_> = m.args.iter().collect();
        let ty = match (&base.ty, op, args.as_slice()) {
            (Ty::Map(..), "set", [k, v]) => Ty::Map(member(self, k)?, member(self, v)?),
            (Ty::Vec(_), "push_front" | "push_back", [v])
            | (Ty::Vec(_), "set" | "insert", [_, v]) => Ty::Vec(member(self, v)?),
            (Ty::Vec(_), "append", [v]) => self.expr(v, None)?.ty,
            (Ty::Vec(_), "extend_from_slice", [v]) => self.sdk_vec_slice(v, None)?.ty,
            (Ty::Vec(_), "extend_from_array", [v]) => self.array_literal("vec", v, None)?.ty,
            (Ty::Vec(_), "extend", [v]) => {
                self.sdk_collect(None, None, v, expr::loop_bound(&m.attrs)?)?
                    .ty
            }
            _ => return Ok(()),
        };
        // Throw away the temporary evaluation together with the schema
        // and specialization state. Only the typed retry can emit effects.
        self.inference.constrain(base, &ty);
        Err("give the SDK collection concrete type arguments".into())
    }

    pub(super) fn undecided_slot(&self, slot: u32) -> bool {
        self.inference.bindings.contains_key(&slot)
    }

    pub(super) fn undecided(&self, e: &E) -> bool {
        path(borrows::strip(e))
            .ok()
            .and_then(|id| self.names.get(&id))
            .is_some_and(|(slot, _)| self.undecided_slot(*slot))
    }
}
