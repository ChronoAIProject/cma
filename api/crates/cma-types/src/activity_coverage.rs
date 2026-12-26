//! Retention policy for an authorized Activity page.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_coverage_spec.rs");
use std::time::Duration;

use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{activity::recorded_millis_at_or_after, ActivityQuery, Page};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
    pub retention: Option<ActivityRetention>,
}

impl<T> ActivityPage<T> {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_page(page, retention, r)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(page: Page<T>, retention: Option<ActivityRetention>) -> Self {
        Self {
            items: page.items,
            next_cursor: page.next_cursor,
            retention,
        }
    }

    pub fn map<U>(self, project: impl FnMut(T) -> U) -> ActivityPage<U> {
        ActivityPage {
            items: self.items.into_iter().map(project).collect(),
            next_cursor: self.next_cursor,
            retention: self.retention,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityRetention {
    pub days: u32,
    pub policy_retained_from: String,
    pub includes_older_history: bool,
}

impl ActivityRetention {
    pub fn for_query(policy: Duration, now: OffsetDateTime, query: &ActivityQuery) -> Option<Self> {
        const DAY: u64 = 86_400;
        let seconds = policy.as_secs();
        let days = u32::try_from(seconds / DAY).ok()?;
        if days == 0 || !seconds.is_multiple_of(DAY) || policy.subsec_nanos() != 0 {
            return None;
        }
        let cutoff = now.checked_sub(time::Duration::days(i64::from(days)))?;
        // Compare at the same precision as the store's inclusive start and exclusive end.
        let cutoff_ms = recorded_millis_at_or_after(cutoff.unix_timestamp_nanos());
        let (from, before) = query.recorded_bounds_ms().ok()?;
        Some(Self {
            days,
            policy_retained_from: cutoff.format(&Rfc3339).ok()?,
            includes_older_history: from.is_some_and(|from| i128::from(from) < cutoff_ms)
                || before.is_some_and(|before| i128::from(before) <= cutoff_ms),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_boundary_compares_explicit_filters_at_store_precision() {
        let now = OffsetDateTime::parse("2026-01-02T00:00:00.0005Z", &Rfc3339).unwrap();
        for (from, before, expected) in [
            (None, None, false),
            (Some("2026-01-01T07:59:59.999+08:00"), None, true),
            (Some("2026-01-01T08:00:00+08:00"), None, true),
            (Some("2026-01-01T08:00:00.000001+08:00"), None, false),
            (None, Some("2026-01-01T00:00:00Z"), true),
            (None, Some("2026-01-01T00:00:00.000001Z"), true),
            (None, Some("2026-01-01T00:00:00.001Z"), true),
            (None, Some("2026-01-01T00:00:00.001001Z"), false),
        ] {
            let policy = ActivityRetention::for_query(
                Duration::from_secs(86_400),
                now,
                &ActivityQuery {
                    recorded_from: from.map(str::to_owned),
                    recorded_before: before.map(str::to_owned),
                    ..ActivityQuery::default()
                },
            )
            .unwrap();
            assert_eq!(policy.days, 1);
            assert_eq!(policy.policy_retained_from, "2026-01-01T00:00:00.0005Z");
            assert_eq!(policy.includes_older_history, expected);
        }
    }
}
