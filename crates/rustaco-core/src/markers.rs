//! Monaco's `MarkerService` (`platform/markers/common/markerService.js`): diagnostics keyed by owner and
//! resource, read back with a filter.
//!
//! Resources are plain strings here; Monaco's URIs compare by their string form. Entries are kept in the order
//! they were first inserted, which is the order Monaco's nested maps iterate in, so reads come out the same.

/// Monaco's `MarkerSeverity`: 1 hint, 2 info, 4 warning, 8 error.
pub const HINT: i64 = 1;
pub const INFO: i64 = 2;
pub const WARNING: i64 = 4;
pub const ERROR: i64 = 8;

/// The input of `_toMarker`: an `IMarkerData` with its optional fields as given.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkerInput {
    pub code: Option<String>,
    pub severity: i64,
    pub message: Option<String>,
    pub source: Option<String>,
    pub start_line_number: Option<i64>,
    pub start_column: Option<i64>,
    pub end_line_number: Option<i64>,
    pub end_column: Option<i64>,
}

/// A sanitised marker, as `_toMarker` returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Marker {
    pub owner: String,
    pub resource: String,
    pub code: Option<String>,
    pub severity: i64,
    pub message: String,
    pub source: Option<String>,
    pub start_line_number: i64,
    pub start_column: i64,
    pub end_line_number: i64,
    pub end_column: i64,
}

/// `read`'s filter. `take` of `None` or a value of zero or less means no limit, as Monaco reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkerFilter {
    pub owner: Option<String>,
    pub resource: Option<String>,
    pub severities: Option<i64>,
    pub take: Option<i64>,
}

#[derive(Clone, Debug)]
struct Entry {
    owner: String,
    resource: String,
    markers: Vec<Marker>,
    is_truncated: bool,
}

/// Monaco's `MarkerService`, without the events. `changeOne` and `changeAll` report what changed, which
/// is what Monaco fires.
#[derive(Clone, Debug, Default)]
pub struct MarkerService {
    entries: Vec<Entry>,
    /// The resources whose markers changed since the last `take_changes`, in the order they changed.
    changed: Vec<String>,
}

/// Monaco's `_toMarker`: a marker without a message is dropped, and the positions are made consistent.
fn to_marker(owner: &str, resource: &str, data: &MarkerInput) -> Option<Marker> {
    let message = data.message.clone().filter(|m| !m.is_empty())?;
    let start_line_number = match data.start_line_number {
        Some(v) if v > 0 => v,
        _ => 1,
    };
    let start_column = match data.start_column {
        Some(v) if v > 0 => v,
        _ => 1,
    };
    let end_line_number = match data.end_line_number {
        Some(v) if v >= start_line_number => v,
        _ => start_line_number,
    };
    let end_column = match data.end_column {
        Some(v) if v > 0 => v,
        _ => start_column,
    };
    Some(Marker {
        owner: owner.to_string(),
        resource: resource.to_string(),
        code: data.code.clone(),
        severity: data.severity,
        message,
        source: data.source.clone(),
        start_line_number,
        start_column,
        end_line_number,
        end_column,
    })
}

/// Monaco's `_accept`: no severity filter accepts everything, otherwise the marker's severity bits must all
/// be in the mask.
fn accept(marker: &Marker, severities: Option<i64>) -> bool {
    match severities {
        None => true,
        Some(mask) => (mask & marker.severity) == marker.severity,
    }
}

impl MarkerService {
    pub fn new() -> Self {
        Self::default()
    }

    /// Monaco's `changeOne(owner, resource, markerData, options)`. An empty `markers` removes the entry and
    /// reports whether it was there. Otherwise the entry is replaced, even when every marker is dropped, and
    /// the change is always reported.
    pub fn change_one(
        &mut self,
        owner: &str,
        resource: &str,
        markers: &[MarkerInput],
        is_truncated: bool,
    ) -> bool {
        if markers.is_empty() {
            let removed = self.remove_entry(owner, resource);
            if removed {
                self.changed.push(resource.to_string());
            }
            return removed;
        }
        let markers: Vec<Marker> = markers
            .iter()
            .filter_map(|m| to_marker(owner, resource, m))
            .collect();
        self.set_entry(owner, resource, markers, is_truncated);
        self.changed.push(resource.to_string());
        true
    }

    /// The resources that changed since the last call, each once, in order. Monaco's `onMarkerChanged` merges
    /// the changes of one tick into one event, which is this list.
    pub fn take_changes(&mut self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in std::mem::take(&mut self.changed) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    /// Monaco's `changeAll(owner, data)`: every entry of `owner` is removed, then `data` is added, grouped by
    /// resource. Returns the resources that changed, in the order Monaco reports them.
    pub fn change_all(&mut self, owner: &str, data: &[(String, MarkerInput)]) -> Vec<String> {
        let mut changes = Vec::new();
        let existing: Vec<(String, Option<String>)> = self
            .entries
            .iter()
            .filter(|e| e.owner == owner)
            .map(|e| {
                (
                    e.resource.clone(),
                    e.markers.first().map(|m| m.resource.clone()),
                )
            })
            .collect();
        for (resource, first) in existing {
            if let Some(first) = first {
                changes.push(first);
                self.remove_entry(owner, &resource);
            }
        }
        let mut groups: Vec<(String, Vec<Marker>)> = Vec::new();
        for (resource, input) in data {
            let Some(marker) = to_marker(owner, resource, input) else {
                continue;
            };
            match groups.iter_mut().find(|(r, _)| r == resource) {
                Some((_, markers)) => markers.push(marker),
                None => {
                    changes.push(resource.clone());
                    groups.push((resource.clone(), vec![marker]));
                }
            }
        }
        for (resource, markers) in groups {
            self.set_entry(owner, &resource, markers, false);
        }
        self.changed.extend(changes.iter().cloned());
        changes
    }

    /// Monaco's `removeAllMarkers(owner)`: `changeAll(owner, [])`.
    pub fn remove_all(&mut self, owner: &str) -> Vec<String> {
        self.change_all(owner, &[])
    }

    /// Monaco's `read(filter)`.
    pub fn read(&self, filter: &MarkerFilter) -> Vec<Marker> {
        let take = filter.take.filter(|&t| t > 0).map(|t| t as usize);
        let full = |len: usize| take.is_some_and(|t| len >= t);
        let mut result: Vec<Marker> = Vec::new();
        match (&filter.owner, &filter.resource) {
            (Some(owner), Some(resource)) => {
                if let Some(entry) = self.find(owner, resource) {
                    for marker in &entry.markers {
                        if full(result.len()) {
                            break;
                        }
                        if accept(marker, filter.severities) {
                            result.push(marker.clone());
                        }
                    }
                }
            }
            _ => {
                for entry in self.iteration_order(filter) {
                    for marker in &entry.markers {
                        if full(result.len()) {
                            break;
                        }
                        if accept(marker, filter.severities) {
                            result.push(marker.clone());
                        }
                    }
                }
            }
        }
        result
    }

    /// The entries a read without both owner and resource visits, in Monaco's order: by resource, the owners
    /// in insertion order; by owner, the resources in insertion order; and with neither, owner by owner.
    fn iteration_order(&self, filter: &MarkerFilter) -> Vec<&Entry> {
        let selected: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| {
                filter.owner.as_ref().is_none_or(|o| *o == e.owner)
                    && filter.resource.as_ref().is_none_or(|r| *r == e.resource)
            })
            .collect();
        if filter.owner.is_some() || filter.resource.is_some() {
            return selected;
        }
        let mut owners: Vec<&str> = Vec::new();
        for e in &selected {
            if !owners.contains(&e.owner.as_str()) {
                owners.push(&e.owner);
            }
        }
        owners
            .into_iter()
            .flat_map(|owner| selected.iter().copied().filter(move |e| e.owner == owner))
            .collect()
    }

    fn find(&self, owner: &str, resource: &str) -> Option<&Entry> {
        self.entries
            .iter()
            .find(|e| e.owner == owner && e.resource == resource)
    }

    fn set_entry(&mut self, owner: &str, resource: &str, markers: Vec<Marker>, is_truncated: bool) {
        match self
            .entries
            .iter_mut()
            .find(|e| e.owner == owner && e.resource == resource)
        {
            Some(entry) => {
                entry.markers = markers;
                entry.is_truncated = is_truncated;
            }
            None => self.entries.push(Entry {
                owner: owner.to_string(),
                resource: resource.to_string(),
                markers,
                is_truncated,
            }),
        }
    }

    fn remove_entry(&mut self, owner: &str, resource: &str) -> bool {
        let before = self.entries.len();
        self.entries
            .retain(|e| !(e.owner == owner && e.resource == resource));
        self.entries.len() != before
    }
}
