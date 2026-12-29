#![no_std]

/// Select a middle element without allocating. Even and empty batches
/// have no unique middle position.
pub fn middle<T: Ord + Copy, const N: usize>(samples: [T; N]) -> Option<T> {
    if N.is_multiple_of(2) {
        return None;
    }
    #[cfg(feature = "sort")]
    {
        let mut samples = samples;
        samples.sort_unstable();
        Some(samples[N / 2])
    }
    #[cfg(not(feature = "sort"))]
    {
        // Rank candidates directly. Strict comparisons handle ties.
        samples.iter().copied().find(|x| {
            let below = samples.iter().filter(|&y| y < x).count();
            let above = samples.iter().filter(|&y| y > x).count();
            below <= N / 2 && above <= N / 2
        })
    }
}
