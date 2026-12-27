//! The random numbers behind course generation.
//!
//! A map seed has to build the same course on every machine and in every
//! future version, or a shared seed stops meaning anything. Library
//! generators like rand's `StdRng` say outright that they may change between
//! versions, so courses use this one instead. It is SplitMix64, and the way it
//! turns its output into ranges, coin flips and shuffles is spelled out here
//! too, since that is just as much a part of which course a seed gives.
//!
//! Changing anything in this file changes every course.

use std::ops::{Range, RangeInclusive};

pub struct CourseRng {
    state: u64,
}

impl CourseRng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number in `[0, 1)` with 53 bits of precision.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }

    /// A number below `n`, which must not be 0.
    fn below(&mut self, n: u64) -> u64 {
        ((self.next_u64() as u128 * n as u128) >> 64) as u64
    }

    pub fn random_range<R: SampleRange>(&mut self, range: R) -> R::Output {
        range.sample(self)
    }

    /// True with probability `p`.
    pub fn random_bool(&mut self, p: f64) -> bool {
        self.unit() < p
    }

    /// Put `items` in a random order.
    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            items.swap(i, j);
        }
    }
}

/// A range `CourseRng::random_range` can pick from.
pub trait SampleRange {
    type Output;
    fn sample(self, rng: &mut CourseRng) -> Self::Output;
}

impl SampleRange for Range<f32> {
    type Output = f32;
    fn sample(self, rng: &mut CourseRng) -> f32 {
        assert!(self.start < self.end, "empty range");
        let x = self.start + (self.end - self.start) * rng.unit() as f32;
        // Rounding to f32 can land exactly on the end.
        if x < self.end { x } else { self.start }
    }
}

macro_rules! int_ranges {
    ($($t:ty),*) => {$(
        impl SampleRange for Range<$t> {
            type Output = $t;
            fn sample(self, rng: &mut CourseRng) -> $t {
                assert!(self.start < self.end, "empty range");
                let span = (self.end as i128 - self.start as i128) as u64;
                (self.start as i128 + rng.below(span) as i128) as $t
            }
        }

        impl SampleRange for RangeInclusive<$t> {
            type Output = $t;
            fn sample(self, rng: &mut CourseRng) -> $t {
                let (start, end) = self.into_inner();
                assert!(start <= end, "empty range");
                let span = (end as i128 - start as i128 + 1) as u64;
                (start as i128 + rng.below(span) as i128) as $t
            }
        }
    )*};
}

// Only usize, so integer literals in a range need no type written on them.
int_ranges!(usize);

#[cfg(test)]
mod tests {
    use super::CourseRng;

    /// SplitMix64's published output for seed 0, so a slip in the constants
    /// shows up here rather than as every course quietly changing.
    #[test]
    fn matches_the_reference_splitmix64() {
        let mut rng = CourseRng::new(0);
        assert_eq!(rng.next_u64(), 0xe220_a839_7b1d_cdaf);
        assert_eq!(rng.next_u64(), 0x6e78_9e6a_a1b9_65f4);
        assert_eq!(rng.next_u64(), 0x06c4_5d18_8009_454f);
    }

    #[test]
    fn ranges_stay_inside() {
        let mut rng = CourseRng::new(7);
        for _ in 0..10_000 {
            let f = rng.random_range(-0.15f32..0.15);
            assert!((-0.15..0.15).contains(&f));
            assert!((7..=9).contains(&rng.random_range(7..=9)));
            assert!(rng.random_range(0..3usize) < 3);
        }
    }

    #[test]
    fn shuffle_keeps_every_item() {
        let mut rng = CourseRng::new(3);
        let mut items: Vec<u32> = (0..20).collect();
        rng.shuffle(&mut items);
        let mut sorted = items.clone();
        sorted.sort();
        assert_eq!(sorted, (0..20).collect::<Vec<_>>());
        assert_ne!(items, sorted);
    }
}
