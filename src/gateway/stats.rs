use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use serde::Serialize;

use crate::util;

/// Four buckets per power of two, from one microsecond to over an hour: at most 25% off, with no locks and no
/// allocation on the hot path.
const BUCKETS: usize = 4 * 32;

pub struct Stats {
    requests: AtomicU64,
    failures: AtomicU64,
    last_used: AtomicU64,
    buckets: [AtomicU64; BUCKETS],
}

#[derive(Serialize)]
pub struct Summary {
    pub requests: u64,
    pub failures: u64,
    /// Unix time of the latest request, if there was one since the gateway started.
    pub last_used: Option<u64>,
    /// Median time until the server started answering.
    pub median_ms: Option<f64>,
}

impl Default for Stats {
    fn default() -> Self {
        Self {
            requests: AtomicU64::new(0),
            failures: AtomicU64::new(0),
            last_used: AtomicU64::new(0),
            buckets: [const { AtomicU64::new(0) }; BUCKETS],
        }
    }
}

impl Stats {
    pub fn record(&self, elapsed: Duration, succeeded: bool) {
        self.requests.fetch_add(1, Ordering::Relaxed);
        self.last_used.store(util::now(), Ordering::Relaxed);
        if !succeeded {
            self.failures.fetch_add(1, Ordering::Relaxed);
        }
        self.buckets[bucket(elapsed)].fetch_add(1, Ordering::Relaxed);
    }

    /// A request that was answered, but with an error in the answer.
    pub fn failed(&self) {
        self.failures.fetch_add(1, Ordering::Relaxed);
    }

    pub fn summary(&self) -> Summary {
        let last_used = self.last_used.load(Ordering::Relaxed);
        Summary {
            requests: self.requests.load(Ordering::Relaxed),
            failures: self.failures.load(Ordering::Relaxed),
            last_used: (last_used > 0).then_some(last_used),
            median_ms: self.median_ms(),
        }
    }

    fn median_ms(&self) -> Option<f64> {
        let counts: Vec<u64> = self.buckets.iter().map(|count| count.load(Ordering::Relaxed)).collect();
        let half = counts.iter().sum::<u64>().div_ceil(2);
        let mut seen = 0;
        let index = counts.iter().position(|count| {
            seen += count;
            half > 0 && seen >= half
        })?;
        Some(lower_bound(index) / 1000.0)
    }
}

fn bucket(elapsed: Duration) -> usize {
    let micros = u32::try_from(elapsed.as_micros()).unwrap_or(u32::MAX).max(1);
    let power = micros.ilog2();
    let quarter = if power >= 2 { (micros >> (power - 2)) & 3 } else { 0 };
    (power * 4 + quarter) as usize
}

/// Microseconds at which a bucket starts.
fn lower_bound(index: usize) -> f64 {
    let (power, quarter) = (index / 4, index % 4);
    f64::from(1_u32 << power) * (1.0 + f64::from(u8::try_from(quarter).unwrap_or(0)) / 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_median_is_within_a_quarter_of_the_truth() {
        let stats = Stats::default();
        assert!(stats.summary().median_ms.is_none());
        for millis in 1..=99 {
            stats.record(Duration::from_millis(millis), true);
        }
        let median = stats.summary().median_ms.unwrap();
        assert!((40.0..=50.0).contains(&median), "{median}");
    }

    #[test]
    fn extremes_have_a_bucket() {
        assert_eq!(bucket(Duration::ZERO), 0);
        assert!(bucket(Duration::from_secs(1_000_000)) < BUCKETS);
    }
}
