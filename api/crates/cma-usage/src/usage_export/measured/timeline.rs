use super::super::{
    completeness_rules::retained_text_matches,
    measured_timeline_rules::{measured_timeline_count, measured_timeline_revision},
    records::{hash, Captured},
};
use crate::completeness_contract::LifecycleSlice;

pub use super::super::measured_timeline_rules::MeasuredTimelineChange;

// formal: blocked — Serde JSON and SHA-256 produce the original capture digest. The count and revision guards and retained_text_matches prove custody before staging. | measured_usage::measured_timeline_keeps_count_revision_and_digest_priority
pub fn check_timeline(
    slices: &[LifecycleSlice],
    captures: &[Captured],
) -> Result<Option<MeasuredTimelineChange>, serde_json::Error> {
    if let Err(change) = measured_timeline_count(slices.len(), captures.len()) {
        return Ok(Some(change));
    }
    for (slice, capture) in slices.iter().zip(captures) {
        if let Err(change) =
            measured_timeline_revision(slice.source_revision.0, capture.source.revision)
        {
            return Ok(Some(change));
        }
        let digest = hash(&serde_json::to_vec(capture)?);
        if !retained_text_matches(Some(&slice.source_digest), &digest) {
            return Ok(Some(MeasuredTimelineChange::Source));
        }
    }
    Ok(None)
}
