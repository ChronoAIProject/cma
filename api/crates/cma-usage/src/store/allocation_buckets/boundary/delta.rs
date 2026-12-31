//! A newer source head reads only appended intervals, then replays the exact fold.
use super::*;
use crate::allocation_bucket_coverage::{appended_replay, retained_delta_prefix, AppendedReplay};

impl DayBucket {
    // formal: core — Forward the retained BSON cutoff and revisions after the original source validation. | allocation_bucket_coverage::retained_delta_prefix
    pub fn delta_revision(&self, state: &SandboxUsage, range: Range) -> Result<Option<u64>> {
        // This also enforces identity, baseline and monotonic source metadata.
        // An older projected tail is deliberately not reusable by itself.
        let _complete_projection = self.validate_source(state)?;
        check_bucket_start(self.day, range.from)?;
        check_bucket_range(
            Range {
                from: self.day,
                to: self.day + DAY,
            },
            range,
        )?;
        Ok(retained_delta_prefix(
            (self.complete_lifecycle, state.complete_lifecycle),
            self.total.projection.continuity.is_some(),
            self.boundary.as_ref().map(Boundary::source),
            self.day + DAY,
            self.last_observed_at,
            self.revision,
            state.revision,
        ))
    }

    // formal: core — Use the proven appended interval action to refuse, reopen the raw read, or run the original allocation fold. | allocation_bucket_coverage::appended_replay
    pub fn project_delta(
        &self,
        state: &SandboxUsage,
        appended: &[UsageEvent],
        range: Range,
    ) -> Result<Option<allocation::Projection>> {
        let revision = self
            .delta_revision(state, range)?
            .ok_or(MetricsError::Unavailable)?;
        match appended_replay(state, revision, self.last_observed_at, appended) {
            AppendedReplay::Refuse => return Err(MetricsError::Unavailable),
            AppendedReplay::FullRead => return Ok(None),
            AppendedReplay::Replay => (),
        }
        // Supported source writers append at the old watermark. Keep the old
        // prefix in its original revision order and replay with the new tail;
        // merging old numeric totals would change f64 rounding and gap checks.
        let mut events = self
            .boundary
            .as_ref()
            .ok_or(MetricsError::Unavailable)?
            .events(state);
        events.extend_from_slice(appended);
        Ok(Some(self.project_with_start(state, &events, range)))
    }
}
