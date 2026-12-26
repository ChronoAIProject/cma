//! Wall-clock timestamps in the one format the model uses.
//!
//! Kept separate so service modules stay focused, and so the date
//! arithmetic is testable on its own. A dedicated date crate would be a
//! dependency earned by one format string.

/// The current time as RFC 3339 in UTC.
pub fn now_rfc3339() -> String {
    rfc3339_at(std::time::SystemTime::now())
}

pub use cma_types::clock::{rfc3339_at, seconds_from_rfc3339};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_are_rfc3339_utc() {
        let ts = now_rfc3339();
        assert!(ts.ends_with('Z'), "got {ts}");
        assert_eq!(ts.len(), 20, "got {ts}");
    }
}
