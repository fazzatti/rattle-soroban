//! Keep the full unrolled storage plan. A loop may share instructions
//! only when every slot, including the last guard, matches its plan.
use super::*;

pub(in super::super) struct Window {
    // The counter starts at -limit * stride and advances by stride.
    pub stride: i64,
    // These additional physical slots need no duplicate instruction.
    pub extra: usize,
}

impl Space {
    pub(in super::super) fn reserves(&self, c: &Call) -> bool {
        self.buffered(c) && allocates(c)
    }

    // An inner allocating loop can still compact independently after an
    // outer expansion. A single counter never drives two nested layouts.
    fn slots(&self, code: &Code) -> Option<usize> {
        code.iter()
            .map(|s| match s {
                Step::Call(c) => Some(usize::from(self.reserves(c))),
                Step::Block(inner) => self.slots(inner),
                Step::If(a, b) => Some(self.slots(a)? + self.slots(b)?),
                Step::Bounded(a, b, _) | Step::While(a, b)
                    if super::super::allocates(self, a) || super::super::allocates(self, b) =>
                {
                    None
                }
                _ => Some(0),
            })
            .sum()
    }

    // Called with exactly one complete, freshly planned loop at the
    // end of offsets. A growing site's capacity can differ on each trip.
    // Reserve its maximum at every occurrence, including the final test.
    // Only host edits have variable capacity and each returns its actual
    // length. Pack, Data and EncodeLe sites already have a fixed width.
    // A nested allocating loop keeps its own layout. If padding doesn't
    // fit, leave the initial plan untouched for the unrolled fallback.
    pub(super) fn pad_growth(&mut self, at: usize, guard: &Code, body: &Code) {
        let (Some(tests), Some(writes)) = (self.slots(guard), self.slots(body)) else {
            return;
        };
        let sites = tests + writes;
        if sites == 0 {
            return;
        }
        let mut sizes = vec![0; sites];
        for (i, &(_, n)) in self.offsets.range(at..).enumerate() {
            sizes[i % sites] = sizes[i % sites].max(n);
        }
        let mut start = self.offsets[at].0;
        let widths = sizes.iter().copied().cycle().take(self.offsets.len() - at);
        if widths.clone().sum::<usize>() > (65536 - start) / 8 {
            return;
        }
        for (slot, n) in self.offsets.range_mut(at..).zip(widths) {
            *slot = (start, n);
            start += 8 * n;
        }
        self.bytes = start;
    }

    pub(in super::super) fn window(
        &self,
        at: usize,
        guard: &Code,
        body: &Code,
        n: u32,
    ) -> Option<Window> {
        if !self.enabled {
            return Some(Window {
                stride: 1,
                extra: 0,
            });
        }
        let tests = self.slots(guard)?;
        let sites = tests + self.slots(body)?;
        if sites == 0 {
            return Some(Window {
                stride: 1,
                extra: 0,
            });
        }
        if n < 2 {
            return None;
        }
        let entries = sites * n as usize + tests;
        let first = self.offsets.get(at)?.0;
        let stride = self.offsets.get(at + sites)?.0 - first;
        // Empty snapshots need no space. A zero increment would fail
        // the progress check so leave those on the unrolled path.
        if stride == 0 {
            return None;
        }
        for index in sites..entries {
            let (base, words) = self.offsets[at + index % sites];
            let offset = base + (index / sites) * stride;
            if self.offsets.get(at + index) != Some(&(offset, words)) {
                return None;
            }
        }
        Some(Window {
            stride: stride as i64,
            extra: entries - sites,
        })
    }

    pub(in super::super) fn skip(&mut self, extra: usize) {
        self.offsets.drain(..extra);
    }
}
