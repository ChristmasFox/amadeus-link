use crate::Metrics;

#[derive(Default)]
struct Average {
    sum: f64,
    count: u64,
}

impl Average {
    fn add(&mut self, value: Option<&f64>) -> Option<f64> {
        if let Some(n) = value {
            self.sum += n;
            self.count += 1;
        }
        if self.count == 0 {
            None
        } else {
            Some(self.sum / self.count as f64)
        }
    }
}

#[derive(Default)]
pub struct Session {
    game: u32,
    start: u64,
    last: u64,
    fps: Average,
    low: Average,
    peaks: [Option<f64>; 2],
}

impl Session {
    pub fn sample(&mut self, now: u64, metrics: &mut Metrics) {
        let Some(&game) = metrics.get("game_id") else {
            return;
        };
        if game as u32 != self.game || now.saturating_sub(self.last) > 30 {
            *self = Self {
                game: game as u32,
                start: now,
                ..Default::default()
            };
        }
        self.last = now;
        metrics.insert("session_seconds", (now - self.start) as f64);
        for (avg, source, target) in [
            (&mut self.fps, "present_fps", "session_avg_fps"),
            (&mut self.low, "present_low_fps", "session_avg_low_fps"),
        ] {
            if let Some(value) = avg.add(metrics.get(source)) {
                metrics.insert(target, value);
            }
        }
        for (peak, (source, target)) in self.peaks.iter_mut().zip([
            ("cpu_temperature_celsius", "session_cpu_peak_celsius"),
            ("gpu_temperature_celsius", "session_gpu_peak_celsius"),
        ]) {
            if let Some(&v) = metrics.get(source) {
                *peak = Some(peak.unwrap_or(0.).max(v));
            }
            if let Some(n) = *peak {
                metrics.insert(target, n);
            }
        }
    }
}

#[cfg(windows)]
pub mod process {
    use super::*;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};
    pub struct Usage {
        start: Instant,
        previous: Option<(Instant, u64)>,
    }
    impl Usage {
        pub fn new() -> Self {
            Self {
                start: Instant::now(),
                previous: None,
            }
        }
        pub fn sample(&mut self, metrics: &mut Metrics) -> u64 {
            let now = Instant::now();
            let secs = self.start.elapsed().as_secs();
            metrics.insert("collector_uptime_seconds", secs as f64);
            let mut mem = PROCESS_MEMORY_COUNTERS::default();
            let mut t = [FILETIME::default(); 4];
            let handle = unsafe { GetCurrentProcess() };
            if unsafe { GetProcessMemoryInfo(handle, &mut mem, size_of_val(&mem) as u32) } != 0 {
                metrics.insert("collector_working_set_bytes", mem.WorkingSetSize as f64);
            }
            let [a, b, k, u] = &mut t;
            if unsafe { GetProcessTimes(handle, a, b, k, u) } != 0 {
                let ticks =
                    |v: &FILETIME| ((v.dwHighDateTime as u64) << 32) | v.dwLowDateTime as u64;
                let total = ticks(k) + ticks(u);
                if let Some((then, last)) = self.previous.replace((now, total)) {
                    let n = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
                    let cpu = total.saturating_sub(last) as f64
                        / (100000. * n * now.duration_since(then).as_secs_f64());
                    metrics.insert("collector_cpu_percent", cpu.min(100.));
                }
            }
            secs
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_ignores_missing_values_and_splits_at_gap_or_change() {
        let mut s = Session::default();
        let mut sample = |t, g, f| {
            let mut m = Metrics::from([("game_id", g), ("gpu_temperature_celsius", 60.)]);
            if let Some(v) = f {
                m.insert("present_fps", v);
            }
            s.sample(t, &mut m);
            m
        };
        sample(2, 1., Some(100.));
        sample(5, 1., None);
        let m = sample(7, 1., Some(120.));
        assert_eq!(m["session_avg_fps"], 110.);
        assert_eq!(m["session_seconds"], 5.);
        assert!(!m.contains_key("session_avg_low_fps"));
        assert_eq!(sample(8, 2., None)["session_seconds"], 0.);
        assert_eq!(sample(40, 2., None)["session_seconds"], 0.);
    }
}
