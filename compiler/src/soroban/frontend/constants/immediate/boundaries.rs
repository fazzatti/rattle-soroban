//! Every offset in an ASCII literal up to and including its actual byte
//! length is a UTF-8 boundary. Preserve the range assertion, the slice,
//! and the original evaluation of the index and receiver.
use super::*;

#[derive(Default)]
struct Ascii {
    // Only top-level, dominating, single-assignment locals. Capacity and
    // a nominal str type alone say nothing about the contents.
    literals: BTreeSet<u32>,
    lengths: BTreeMap<u32, u32>,
}

impl Ascii {
    fn bind(&mut self, prior: &[Step], types: &[Ty], id: u32) {
        let ty = &types[id as usize];
        if *ty == Ty::U32 {
            if let [.., Step::Get(base), Step::Call(_), Step::Call(_)] = prior {
                let input = &types[*base as usize];
                if self.literals.contains(base) && matches!(input, Ty::Slice(t, _) if **t == Ty::U8)
                {
                    let data = Expr::one(input.clone(), Step::Get(*base));
                    if prior.ends_with(&arrays::len(&data).code) {
                        self.lengths.insert(id, *base);
                    }
                }
            }
            return;
        }
        if !matches!(ty, Ty::Text(_) | Ty::Bytes | Ty::Slice(_, _)) {
            return;
        }
        let Some((at, input)) = strings::source(prior, ty) else {
            return;
        };
        let ascii = match &prior[at] {
            Step::Get(slot) => self.literals.contains(slot) && types[*slot as usize] == *input,
            step => strings::literal(step, input).is_some_and(<[u8]>::is_ascii),
        };
        if ascii {
            self.literals.insert(id);
        }
    }

    fn checked(&self, prior: &[Step], types: &[Ty]) -> Option<Expr> {
        let [.., Step::Get(pos), Step::Get(end), Step::Call(_), Step::If(..)] = prior else {
            return None;
        };
        let &base = self.lengths.get(end)?;
        let ty = &types[base as usize];
        if types[*pos as usize] != Ty::U32 {
            return None;
        }
        let data = Expr::one(ty.clone(), Step::Get(base));
        let at = Expr::one(Ty::U32, Step::Get(*pos));
        let n = Expr::one(Ty::U32, Step::Get(*end));
        // Match the complete generated expression, not a bytes_get alone.
        let pattern = text::boundary(&data, &at, &n);
        (pattern.code.len() == 4 && prior.ends_with(&pattern.code))
            .then(|| slices::compare("<=", at, n))
    }

    fn simplify(&mut self, code: &mut Code, types: &[Ty], writes: &[u32], argc: usize, root: bool) {
        for step in std::mem::take(code) {
            code.push(step);
            if let Some(Step::Set(id)) = code.last() {
                if root && *id as usize >= argc && writes[*id as usize] == 1 {
                    self.bind(&code[..code.len() - 1], types, *id);
                }
            } else if let Some(valid) = self.checked(code, types) {
                code.truncate(code.len() - 4);
                code.extend(valid.code);
            } else if let Some(Step::If(a, b)) = code.last_mut() {
                self.simplify(a, types, writes, argc, false);
                self.simplify(b, types, writes, argc, false);
            }
        }
    }
}

pub(super) fn rewrite(m: &mut Method, argc: usize, writes: &[u32]) {
    if m.locals.iter().any(|t| matches!(t, Ty::Text(_))) {
        Ascii::default().simplify(&mut m.code, &m.locals, writes, argc, true);
    }
}

#[cfg(test)]
#[path = "../../../../../tests/internal/ascii_boundaries.rs"]
mod tests;
