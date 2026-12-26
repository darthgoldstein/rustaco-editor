//! `getSpellingSuggestion` of the pinned TypeScript.

/// The candidate closest to `name`, if one is close enough to suggest.
pub fn spelling_suggestion<'a>(name: &[u16], candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let mut search = SpellingSearch::new(name);
    let mut best = None;
    for candidate in candidates {
        if search.is_closer(&candidate.encode_utf16().collect::<Vec<u16>>()) {
            best = Some(candidate);
        }
    }
    best
}

/// `getSpellingSuggestion`, one candidate at a time.
pub struct SpellingSearch<'n> {
    name: &'n [u16],
    best_distance: f64,
}

impl<'n> SpellingSearch<'n> {
    pub fn new(name: &'n [u16]) -> Self {
        SpellingSearch { name, best_distance: (name.len() as f64 * 0.4).floor() + 1.0 }
    }

    /// Whether `candidate` is the best so far.
    pub fn is_closer(&mut self, candidate: &[u16]) -> bool {
        let name = self.name;
        let maximum_length_difference = 2.max((name.len() as f64 * 0.34).floor() as usize);
        if candidate.len().abs_diff(name.len()) > maximum_length_difference || candidate == name {
            return false;
        }
        if candidate.len() < 3 && !same_ignoring_case(candidate, name) {
            return false;
        }
        match levenshtein_with_max(name, candidate, self.best_distance - 0.1) {
            Some(distance) => {
                self.best_distance = distance;
                true
            }
            None => false,
        }
    }
}

fn lower(unit: u16) -> u32 {
    match char::from_u32(u32::from(unit)) {
        Some(c) => c.to_lowercase().next().map_or(u32::from(unit), u32::from),
        None => u32::from(unit),
    }
}

fn same_ignoring_case(a: &[u16], b: &[u16]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(&x, &y)| lower(x) == lower(y))
}

fn levenshtein_with_max(s1: &[u16], s2: &[u16], max: f64) -> Option<f64> {
    let mut previous: Vec<f64> = (0..=s2.len()).map(|i| i as f64).collect();
    let mut current = vec![0.0; s2.len() + 1];
    let big = max + 0.01;
    for i in 1..=s1.len() {
        let c1 = s1[i - 1];
        let row = i as f64;
        let min_j = (if row > max { row - max } else { 1.0 }).ceil() as usize;
        let max_j = (if s2.len() as f64 > max + row { max + row } else { s2.len() as f64 }).floor() as usize;
        current[0] = row;
        let mut column_minimum = row;
        for j in 1..min_j.min(s2.len() + 1) {
            current[j] = big;
        }
        for j in min_j..=max_j {
            let c2 = s2[j - 1];
            let distance = if c1 == c2 {
                previous[j - 1]
            } else {
                let substitution = if lower(c1) == lower(c2) { previous[j - 1] + 0.1 } else { previous[j - 1] + 2.0 };
                (previous[j] + 1.0).min(current[j - 1] + 1.0).min(substitution)
            };
            current[j] = distance;
            column_minimum = column_minimum.min(distance);
        }
        for j in (max_j + 1)..=s2.len() {
            current[j] = big;
        }
        if column_minimum > max {
            return None;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let result = previous[s2.len()];
    (result <= max).then_some(result)
}
