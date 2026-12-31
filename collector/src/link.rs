// A sample is an actual /push attempt. Status checks, retry sleeps and local
// hardware samples must never be counted as successful uploads.
use crate::Metrics;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Reports {
    attempts: VecDeque<Option<u64>>,
    last: Option<(Instant, u64)>,
    interval: Option<u64>,
    failed: u64,
    accepted: u64,
    total: u64,
}

impl Reports {
    pub fn record(&mut self, at: Instant, wall_ms: u64, elapsed: Duration, ok: bool) {
        self.total += 1;
        if ok {
            self.accepted += 1;
            self.failed = 0;
            self.interval = self
                .last
                .map(|(prev, _)| at.saturating_duration_since(prev).as_millis() as u64);
            self.last = Some((at, wall_ms));
        } else {
            self.failed += 1;
        }
        if self.attempts.len() == 20 {
            self.attempts.pop_front();
        }
        self.attempts
            .push_back(ok.then_some(elapsed.as_millis() as u64));
    }

    pub fn snapshot(&self, wall_ms: u64, metrics: &Metrics) -> Value {
        json!({"at":wall_ms,"last":self.last.map(|(_,t)|t),"interval":self.interval,
            "samples":self.attempts,"failed":self.failed,"accepted":self.accepted,"total":self.total,
            "perf":performance(metrics)})
    }
}

pub fn performance(metrics: &Metrics) -> [Option<f64>; 4] {
    let memory = metrics
        .get("memory_total_bytes")
        .filter(|n| **n > 0.)
        .and_then(|total| {
            metrics
                .get("memory_used_bytes")
                .map(|used| 100. * used / total)
        });
    [
        metrics.get("cpu_busy_percent").copied(),
        metrics.get("gpu_busy_percent").copied(),
        memory,
        metrics.get("present_fps").copied(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn measures_real_success_gaps_and_bounded_window() {
        let mut r = Reports::default();
        let start = Instant::now();
        let metrics = Metrics::from([("memory_used_bytes", 1.), ("memory_total_bytes", 4.)]);
        for i in 0..23 {
            r.record(
                start + Duration::from_secs(6 * i),
                6000 * i,
                Duration::from_millis(35),
                i > 0 && i != 21,
            );
            let sample = r.snapshot(6000 * i, &metrics);
            assert_eq!(sample["perf"], json!([null, null, 25.0, null]));
            if i == 0 {
                assert!(sample["last"].is_null());
                assert!(sample["interval"].is_null());
            }
            if i == 21 {
                assert_eq!(sample["failed"], 1);
                assert_eq!(sample["last"], 120000);
            }
            if i == 22 {
                assert_eq!(sample["samples"].as_array().unwrap().len(), 20);
                assert!(sample["samples"][18].is_null());
                assert_eq!(sample["interval"], 12000);
                assert_eq!(sample["accepted"], 21);
                assert_eq!(sample["failed"], 0);
            }
        }
    }
}
