//! Retention policy for an authorized Activity page.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activity_coverage_spec.rs");
use std::time::Duration;

use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::{activity::filters, ActivityQuery, Page};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityPage<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<String>,
    pub retention: Option<ActivityRetention>,
}

impl<T> ActivityPage<T> {
    #[cfg_attr(verus_keep_ghost, verus_spec(r => ensures retained_page(page, retention, r)))]
    // Projection — Activity page adds the retention policy without changing items or cursor.
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(page: Page<T>, retention: Option<ActivityRetention>) -> Self {
        Self {
            items: page.items,
            next_cursor: page.next_cursor,
            retention,
        }
    }

    // formal: core — Project every item in order and keep the cursor and retention. | activity_coverage::ActivityPage::new
    pub fn map<U>(self, project: impl FnMut(T) -> U) -> ActivityPage<U> {
        ActivityPage::new(
            Page {
                items: self.items.into_iter().map(project).collect(),
                next_cursor: self.next_cursor,
            },
            self.retention,
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivityRetention {
    pub days: u32,
    pub policy_retained_from: String,
    pub includes_older_history: bool,
}

impl ActivityRetention {
    // formal: core — Subtract valid whole retention days, format the cutoff, and flag an older requested interval. | activity::filters::retention
    pub fn for_query(policy: Duration, now: OffsetDateTime, query: &ActivityQuery) -> Option<Self> {
        let days = filters::days_policy(policy.as_secs(), policy.subsec_nanos());
        let cutoff = days.and_then(|d| now.checked_sub(time::Duration::days(i64::from(d))));
        let printable = cutoff.and_then(|time| time.format(&Rfc3339).ok().map(|text| (time, text)));
        let (days, includes_older_history) = filters::retention(
            days,
            printable
                .as_ref()
                .map(|(time, _)| time.unix_timestamp_nanos()),
            query.time_bounds(),
        )?;
        Some(Self {
            days,
            policy_retained_from: printable?.1,
            includes_older_history,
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
