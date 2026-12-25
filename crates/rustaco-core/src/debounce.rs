//! Monaco's `LanguageFeatureDebounceService`
//! (`editor/common/services/languageFeatureDebounce.js`): each
//! language feature's recomputation delay adapts to the measured
//! provider time, averaged over a sliding window of six samples
//! per model-and-provider-set, clamped to the feature's bounds.
//! The default delay is one and a half times the minimum, or the
//! overall average of the features seen so far when that is larger.
//!
//! In the standalone editor the environment service reports
//! `isBuilt: false`, so the service is in development mode and
//! every feature gets `NullDebounceInformation`: a fixed delay of
//! one and a half times the minimum, whatever the provider time.
//! That is the behaviour reproduced here; the adaptive path is
//! ported and tested but not selected standalone.

/// Monaco's `clamp` (`base/common/numbers.js`).
pub fn clamp(value: f64, min: f64, max: f64) -> f64 {
    value.max(min).min(max)
}

/// Monaco's `MovingAverage`.
#[derive(Debug, Clone)]
pub struct MovingAverage {
    n: f64,
    val: f64,
}

impl Default for MovingAverage {
    fn default() -> Self {
        MovingAverage { n: 1.0, val: 0.0 }
    }
}

impl MovingAverage {
    pub fn update(&mut self, value: f64) -> f64 {
        self.val += (value - self.val) / self.n;
        self.n += 1.0;
        self.val
    }

    pub fn value(&self) -> f64 {
        self.val
    }
}

/// Monaco's `SlidingWindowAverage`.
#[derive(Debug, Clone)]
pub struct SlidingWindowAverage {
    n: usize,
    val: f64,
    values: Vec<f64>,
    index: usize,
    sum: f64,
}

impl SlidingWindowAverage {
    pub fn new(size: usize) -> Self {
        SlidingWindowAverage {
            n: 0,
            val: 0.0,
            values: vec![0.0; size],
            index: 0,
            sum: 0.0,
        }
    }

    pub fn update(&mut self, value: f64) -> f64 {
        let old = self.values[self.index];
        self.values[self.index] = value;
        self.index = (self.index + 1) % self.values.len();
        self.sum -= old;
        self.sum += value;
        if self.n < self.values.len() {
            self.n += 1;
        }
        self.val = self.sum / self.n as f64;
        self.val
    }

    pub fn value(&self) -> f64 {
        self.val
    }
}

/// Monaco's `doHash` for a number (`base/common/hash.js`), the
/// identity-hash fold of a provider set.
pub fn do_hash_number(value: i32, initial: i32) -> i32 {
    initial.wrapping_mul(31).wrapping_add(value)
}

/// One feature's debounce information (`FeatureDebounceInformation`):
/// a bounded cache of sliding averages keyed by model and provider
/// set. The cache keeps the 50 most recent keys, as Monaco's
/// `LRUCache(50, 0.7)` trims to that bound.
#[derive(Debug, Clone)]
pub struct FeatureDebounce {
    default: f64,
    min: f64,
    max: f64,
    cache: Vec<(String, SlidingWindowAverage)>,
}

impl FeatureDebounce {
    pub fn new(default: f64, min: f64, max: f64) -> Self {
        FeatureDebounce {
            default,
            min,
            max,
            cache: Vec::new(),
        }
    }

    fn get_avg(&mut self, key: &str) -> Option<&mut SlidingWindowAverage> {
        let index = self.cache.iter().position(|(k, _)| k == key)?;
        let entry = self.cache.remove(index);
        self.cache.push(entry);
        self.cache.last_mut().map(|(_, avg)| avg)
    }

    /// The delay for a key: its averaged provider time clamped to
    /// the bounds, or the default when nothing was measured.
    pub fn get(&mut self, key: &str) -> f64 {
        match self.get_avg(key) {
            Some(avg) => clamp(avg.value(), self.min, self.max),
            None => self.default(),
        }
    }

    /// Records a measured provider time and answers the new delay.
    pub fn update(&mut self, key: &str, value: f64) -> f64 {
        if self.get_avg(key).is_none() {
            self.cache.push((key.to_string(), SlidingWindowAverage::new(6)));
            if self.cache.len() > 50 {
                self.cache.remove(0);
            }
        }
        let avg = self.get_avg(key).expect("just inserted");
        clamp(avg.update(value), self.min, self.max)
    }

    fn overall(&self) -> f64 {
        let mut result = MovingAverage::default();
        for (_, avg) in &self.cache {
            result.update(avg.value());
        }
        result.value()
    }

    /// The default delay: the overall measured average when there
    /// is one, else the feature's starting default, clamped.
    pub fn default(&self) -> f64 {
        let overall = self.overall() as i32;
        let value = if overall != 0 {
            overall as f64
        } else {
            self.default
        };
        clamp(value, self.min, self.max)
    }
}

/// One feature's debounce information: the adaptive form, or the
/// null form development mode selects.
#[derive(Debug, Clone)]
pub enum DebounceInfo {
    Null(f64),
    Feature(FeatureDebounce),
}

impl DebounceInfo {
    pub fn get(&mut self, key: &str) -> f64 {
        match self {
            DebounceInfo::Null(delay) => *delay,
            DebounceInfo::Feature(info) => info.get(key),
        }
    }

    pub fn update(&mut self, key: &str, value: f64) -> f64 {
        match self {
            DebounceInfo::Null(delay) => *delay,
            DebounceInfo::Feature(info) => info.update(key, value),
        }
    }

    pub fn default(&self) -> f64 {
        match self {
            DebounceInfo::Null(delay) => *delay,
            DebounceInfo::Feature(info) => info.default(),
        }
    }
}

/// The service (`LanguageFeatureDebounceService`): one
/// `DebounceInfo` per feature identity and minimum (and key).
/// In development mode — the standalone editor, whose environment
/// service reports `isBuilt: false` — every feature gets the null
/// information at one and a half times its minimum. Otherwise the
/// adaptive information is created with a default of the overall
/// average of the features seen so far, or one and a half times
/// the minimum.
#[derive(Debug)]
pub struct DebounceService {
    dev: bool,
    data: Vec<(String, DebounceInfo)>,
}

impl Default for DebounceService {
    fn default() -> Self {
        DebounceService::standalone()
    }
}

impl DebounceService {
    /// The standalone editor's service (development mode).
    pub fn standalone() -> Self {
        DebounceService {
            dev: true,
            data: Vec::new(),
        }
    }

    pub fn built() -> Self {
        DebounceService {
            dev: false,
            data: Vec::new(),
        }
    }

    fn overall_average(&self) -> f64 {
        let mut result = MovingAverage::default();
        for (_, info) in &self.data {
            result.update(info.default());
        }
        result.value()
    }

    /// The debounce information for a feature, creating it on
    /// first use. `feature` is the registry's identity hash.
    pub fn for_feature(
        &mut self,
        feature: i32,
        min: Option<f64>,
        max: Option<f64>,
        key: Option<&str>,
    ) -> &mut DebounceInfo {
        let min = min.unwrap_or(50.0);
        let max = max.unwrap_or(min * min);
        let extra = key.unwrap_or("");
        let map_key = if extra.is_empty() {
            format!("{feature},{min}")
        } else {
            format!("{feature},{min},{extra}")
        };
        if let Some(index) = self.data.iter().position(|(k, _)| *k == map_key) {
            return &mut self.data[index].1;
        }
        let info = if self.dev {
            DebounceInfo::Null(min * 1.5)
        } else {
            let overall = self.overall_average() as i32;
            let default = if overall != 0 {
                overall as f64
            } else {
                min * 1.5
            };
            DebounceInfo::Feature(FeatureDebounce::new(default, min, max))
        };
        self.data.push((map_key, info));
        &mut self.data.last_mut().expect("just inserted").1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliding_window_average() {
        let mut avg = SlidingWindowAverage::new(6);
        assert_eq!(avg.update(60.0), 60.0);
        assert_eq!(avg.update(120.0), 90.0);
        for _ in 0..4 {
            avg.update(0.0);
        }
        assert_eq!(avg.value(), 30.0);
        // The seventh sample evicts the first.
        assert_eq!(avg.update(60.0), 30.0);
    }

    #[test]
    fn feature_debounce_defaults_and_clamps() {
        let mut service = DebounceService::built();
        // Folding: min 200, so the first delay is 300.
        let folding = service.for_feature(1, Some(200.0), None, None);
        assert_eq!(folding.get("m"), 300.0);
        // A slow provider raises the delay to its measured time.
        assert_eq!(folding.update("m", 800.0), 800.0);
        assert_eq!(folding.get("m"), 800.0);
        // A fast one is clamped to the minimum.
        assert_eq!(folding.update("other", 10.0), 200.0);
        // Links: min 1000, max 4000; its default is the overall
        // average of the features so far (folding's default, the
        // mean of 800 and 10 clamped to 200..40000, i.e. 405),
        // clamped up to the minimum.
        let links = service.for_feature(2, Some(1000.0), Some(4000.0), None);
        assert_eq!(links.get("m"), 1000.0);
        assert_eq!(links.update("m", 9000.0), 4000.0);
    }

    #[test]
    fn standalone_is_fixed_at_one_and_a_half_minimum() {
        // The standalone environment service reports
        // `isBuilt: false`, so the delay never adapts.
        let mut service = DebounceService::standalone();
        let folding = service.for_feature(1, Some(200.0), None, None);
        assert_eq!(folding.get("m"), 300.0);
        assert_eq!(folding.update("m", 5000.0), 300.0);
        assert_eq!(folding.get("m"), 300.0);
        let linked = service.for_feature(2, None, Some(200.0), None);
        assert_eq!(linked.get("m"), 75.0);
    }

    #[test]
    fn same_feature_and_min_share() {
        let mut service = DebounceService::built();
        service
            .for_feature(7, Some(250.0), None, None)
            .update("m", 500.0);
        // CodeLens provide and resolve pass the same registry and
        // minimum (Monaco reads `key`, not the `salt` they pass),
        // so they share one information.
        let again = service.for_feature(7, Some(250.0), None, None);
        assert_eq!(again.get("m"), 500.0);
    }
}
