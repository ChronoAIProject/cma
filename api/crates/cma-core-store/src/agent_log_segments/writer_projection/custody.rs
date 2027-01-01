//! Retained identity and progress of a publication projection.

use super::SourceFormat;
use crate::agent_log_segments::writer_plan::rollover::append_batch_size_allowed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("custody_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionHead<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub evidence_generation: &'a str,
    pub last_seq: i64,
}

// Rule — Require the source-specific revision transition and the original Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_projection_start_rule(source, before_ordinal, revision, agents, allowed)))]
pub fn starts(
    source: SourceFormat,
    before_ordinal: i64,
    revision: (i64, i64),
    agents: (&str, &str, &str),
) -> bool {
    let revision_valid = match source {
        SourceFormat::Legacy => before_ordinal == 0 && revision.1 == 1,
        SourceFormat::Segmented => revision.0.checked_add(1) == Some(revision.1),
    };
    revision_valid && agents.0 == agents.1 && agents.1 == agents.2
}

// Rule — Keep the adopted lineage and advance both sequence observations by the admitted batch.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures writer_projection_progress_rule(before, after, incarnation, conversation, pending, allowed)))]
pub fn progresses(
    before: ProjectionHead<'_>,
    after: ProjectionHead<'_>,
    incarnation: &str,
    conversation: (u64, u64),
    pending: usize,
) -> bool {
    if !append_batch_size_allowed(pending)
        || before.incarnation != incarnation
        || after.agent != before.agent
        || after.incarnation != before.incarnation
        || after.evidence_generation != before.evidence_generation
        || after.last_seq.checked_sub(before.last_seq) != Some(pending as i64)
    {
        return false;
    }
    before.last_seq >= 0
        && before.last_seq as u64 == conversation.0
        && after.last_seq >= 0
        && after.last_seq as u64 == conversation.1
}
