//! Naive reference implementations: the forever-oracle (MS-9).
//!
//! Plain `Vec` forms with shift-on-evict and an independent rank
//! computation. Differential tests in `tests/differential.rs` prove the
//! real ring matches these exactly. The oracle is never deleted and never
//! optimized (the only survivor of any retirement).

use core::ops::RangeInclusive;

use crate::{CounterDelta, DISCLOSURE_MIN_SAMPLES, DistributionRead, Sample, SampleTier};

/// Oracle for [`crate::SampleRing`]: oldest sample at index `0`, eviction
/// shifts the whole `Vec`.
#[derive(Debug, Clone, Default)]
pub struct OracleRing {
    capacity: usize,
    items: Vec<Sample>,
}

impl OracleRing {
    /// New empty oracle with the given capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            items: Vec::new(),
        }
    }

    /// Push one sample, mirroring the real ring: `None` when accepted
    /// without eviction, `Some(oldest)` when full, and the sample itself
    /// when the capacity is zero.
    pub fn push(&mut self, sample: Sample) -> Option<Sample> {
        if self.capacity == 0 {
            return Some(sample);
        }
        if self.items.len() == self.capacity {
            let oldest = self.items.remove(0);
            self.items.push(sample);
            Some(oldest)
        } else {
            self.items.push(sample);
            None
        }
    }

    /// Oldest-first iterator over the live samples.
    pub fn iter(&self) -> core::slice::Iter<'_, Sample> {
        self.items.iter()
    }

    /// Number of live samples.
    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether no sample is stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Newest sample, when one is stored.
    #[must_use]
    pub fn last(&self) -> Option<&Sample> {
        self.items.last()
    }

    /// Samples in `range`, insertion order.
    pub fn window(&self, range: RangeInclusive<u64>) -> impl Iterator<Item = &Sample> {
        self.items
            .iter()
            .filter(move |sample| sample.ns() >= *range.start() && sample.ns() <= *range.end())
    }

    /// The newest `n` samples, oldest first.
    pub fn latest(&self, n: usize) -> impl Iterator<Item = &Sample> {
        let skip = self.items.len().saturating_sub(n);
        self.items.iter().skip(skip)
    }

    /// Nearest-rank quantile, computed independently: total-order sort plus
    /// the rank formula written out by hand.
    #[must_use]
    pub fn quantile(&self, q: f64) -> DistributionRead {
        let mut values: Vec<f64> = self
            .items
            .iter()
            .map(Sample::value)
            .filter(|value| !value.is_nan())
            .collect();
        values.sort_by(f64::total_cmp);
        let n = values.len();
        let value = if n == 0 || !(0.0..=1.0).contains(&q) {
            None
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            // rank clamped to 1..=n
            let rank = (q * n as f64).ceil().clamp(1.0, n as f64) as usize;
            values.get(rank - 1).copied()
        };
        DistributionRead {
            value,
            count: n,
            tier: SampleTier::of(n),
        }
    }

    /// Naive mean: sum every value, divide once.
    #[must_use]
    pub fn mean(&self) -> DistributionRead {
        let values: Vec<f64> = self
            .items
            .iter()
            .map(Sample::value)
            .filter(|value| !value.is_nan())
            .collect();
        let count = values.len();
        let value = if count == 0 {
            None
        } else {
            let sum: f64 = values.iter().sum();
            Some(sum / count as f64)
        };
        DistributionRead {
            value,
            count,
            tier: SampleTier::of(count),
        }
    }

    /// Naive counter delta view: walk pairs, flag drops as resets.
    #[must_use]
    pub fn counter_deltas(&self) -> Vec<CounterDelta> {
        let mut out = Vec::new();
        let mut prev: Option<f64> = None;
        for sample in &self.items {
            if let Some(previous) = prev {
                let value = sample.value();
                if value >= previous {
                    out.push(CounterDelta {
                        ns: sample.ns(),
                        delta: value - previous,
                        reset: false,
                    });
                } else {
                    out.push(CounterDelta {
                        ns: sample.ns(),
                        delta: value,
                        reset: true,
                    });
                }
            }
            prev = Some(sample.value());
        }
        out
    }
}

impl<'a> IntoIterator for &'a OracleRing {
    type Item = &'a Sample;
    type IntoIter = core::slice::Iter<'a, Sample>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// Naive merge: concatenate and stable-sort by timestamp.
#[must_use]
pub fn merge_sorted(a: &[Sample], b: &[Sample]) -> Vec<Sample> {
    let mut out: Vec<Sample> = a.iter().chain(b.iter()).copied().collect();
    out.sort_by_key(Sample::ns);
    out
}

/// Oracle disclosure floor, restated so a differential test can catch a
/// threshold drift between the real read and this reference.
#[must_use]
pub const fn disclosure_floor() -> usize {
    DISCLOSURE_MIN_SAMPLES
}
