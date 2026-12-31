//! Pure custody, replay and emission decisions for measured usage publication.
use crate::{
    measured_completeness_rules::optional_measured_text,
    measured_prepare_rules::{
        measured_bridge_resource_match, measured_prepare_boundary, measured_prepare_endpoint,
        MeasuredPrepareResource,
    },
    report_view_finish_rules::signed_count,
    usage_outbox_rules::outbox_bytes_match,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct MeasuredPublicationHead<'a> {
    pub fact_id: &'a str,
    pub revision: u64,
    pub event_id: &'a str,
    pub digest: &'a str,
    pub evidence_id: &'a str,
    pub input_digest: &'a str,
    pub resource: MeasuredPrepareResource<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures measured_publication_same_head_rule(current, expected, same)
))]
pub fn measured_publication_same_head(
    current: Option<MeasuredPublicationHead<'_>>,
    expected: Option<MeasuredPublicationHead<'_>>,
) -> bool {
    match (current, expected) {
        (None, None) => true,
        (Some(current), Some(expected)) => {
            current.fact_id == expected.fact_id
                && current.revision == expected.revision
                && current.event_id == expected.event_id
                && current.digest == expected.digest
                && current.evidence_id == expected.evidence_id
                && current.input_digest == expected.input_digest
                && measured_bridge_resource_match(current.resource, expected.resource, false)
                && measured_bridge_resource_match(current.resource, expected.resource, true)
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredPublicationWrite {
    Hold,
    Fact,
    Unchanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredPublicationPlan {
    pub retain_manifest: bool,
    pub write: MeasuredPublicationWrite,
    pub stage_hold: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures measured_publication_plan_rule(current, expected, proposed, hold, advance, plan)
))]
pub fn measured_publication_plan(
    current: Option<MeasuredPublicationHead<'_>>,
    expected: Option<MeasuredPublicationHead<'_>>,
    proposed: Option<&str>,
    hold: Option<&str>,
    advance: bool,
) -> Option<MeasuredPublicationPlan> {
    if !measured_publication_same_head(current, expected) {
        return None;
    }
    let unchanged = match current {
        Some(head) => optional_measured_text(Some(head.input_digest), proposed),
        None => false,
    };
    let held = hold.is_some();
    let write = if held {
        MeasuredPublicationWrite::Hold
    } else if unchanged {
        MeasuredPublicationWrite::Unchanged
    } else {
        MeasuredPublicationWrite::Fact
    };
    Some(MeasuredPublicationPlan {
        retain_manifest: !unchanged || held || !advance,
        write,
        stage_hold: held && advance,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredPublicationStream<'a> {
    pub id: &'a str,
    pub source: &'a str,
    pub epoch: &'a str,
    pub namespace: &'a str,
    pub owner: &'a str,
    pub issuer: &'a str,
    pub sandbox: &'a str,
    pub capture: u64,
    pub tracking: u64,
    pub next: u64,
    pub replay: u64,
    pub replay_turn: bool,
    pub sequence: u64,
    pub previous: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures measured_publication_same_stream_rule(input, lease, same)
))]
pub fn measured_publication_same_stream(
    input: &MeasuredPublicationStream<'_>,
    lease: &MeasuredPublicationStream<'_>,
) -> bool {
    input.id == lease.id
        && input.source == lease.source
        && input.epoch == lease.epoch
        && input.namespace == lease.namespace
        && input.owner == lease.owner
        && input.issuer == lease.issuer
        && input.sandbox == lease.sandbox
        && input.capture == lease.capture
        && input.tracking == lease.tracking
        && input.next == lease.next
        && input.replay == lease.replay
        && input.replay_turn == lease.replay_turn
        && input.sequence == lease.sequence
        && optional_measured_text(input.previous, lease.previous)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeasuredPublicationPositions {
    pub next: u64,
    pub replay: u64,
    pub replay_turn: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(updated =>
    requires !advance || minute as int + 60 <= u64::MAX as int,
    ensures measured_publication_positions_rule(current, minute, capture, now, replay, advance, updated)
))]
pub fn measured_publication_positions(
    current: MeasuredPublicationPositions,
    minute: u64,
    capture: u64,
    now: u64,
    replay: bool,
    advance: bool,
) -> MeasuredPublicationPositions {
    if !advance {
        return current;
    }
    let end = measured_prepare_endpoint(minute, 60);
    if replay {
        let replay = if end < current.next {
            end
        } else {
            capture
                .max(measured_prepare_boundary(now, 30 * 86_400))
                .min(current.next)
        };
        MeasuredPublicationPositions {
            replay,
            replay_turn: false,
            ..current
        }
    } else {
        MeasuredPublicationPositions {
            next: end,
            replay_turn: current.replay < end,
            ..current
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredCompletenessRoute {
    Skip,
    Stage,
    ReadRetained,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures measured_publication_completeness_rule(write, enabled, route)
))]
pub fn measured_publication_completeness(
    write: MeasuredPublicationWrite,
    enabled: bool,
) -> MeasuredCompletenessRoute {
    match write {
        MeasuredPublicationWrite::Hold => MeasuredCompletenessRoute::Skip,
        _ if enabled => MeasuredCompletenessRoute::Stage,
        _ => MeasuredCompletenessRoute::ReadRetained,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredManifestRecord<'a> {
    pub id: &'a str,
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub digest: &'a str,
    pub bytes: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredStoredManifest<'a> {
    pub fields: usize,
    pub id: Option<&'a str>,
    pub version: Option<i64>,
    pub stream: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub source: Option<&'a str>,
    pub part: Option<i64>,
    pub digest: Option<&'a str>,
    pub bytes: Option<&'a [u8]>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredRetention {
    Insert,
    Retain,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(decision =>
    ensures measured_publication_retention_rule(stored, expected, decision)
))]
pub fn measured_publication_retention(
    stored: Option<&MeasuredStoredManifest<'_>>,
    expected: &MeasuredManifestRecord<'_>,
) -> MeasuredRetention {
    let Some(stored) = stored else {
        return MeasuredRetention::Insert;
    };
    if stored.fields != 9
        || stored.version != Some(1)
        || stored.part != Some(0)
        || !optional_measured_text(stored.id, Some(expected.id))
        || !optional_measured_text(stored.stream, Some(expected.stream))
        || !optional_measured_text(stored.owner, Some(expected.owner))
        || !optional_measured_text(stored.sandbox, Some(expected.sandbox))
        || !optional_measured_text(stored.source, Some(expected.digest))
        || !optional_measured_text(stored.digest, Some(expected.digest))
    {
        return MeasuredRetention::Refuse;
    }
    match stored.bytes {
        Some(bytes) if outbox_bytes_match(bytes, expected.bytes) => MeasuredRetention::Retain,
        _ => MeasuredRetention::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MeasuredAppendError {
    EventId,
    Sequence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(fields =>
    requires previous < u64::MAX,
    ensures measured_publication_append_rule(previous, event_id, fields)
))]
pub fn measured_publication_append(
    previous: u64,
    event_id: Option<&str>,
) -> Result<(&str, i64), MeasuredAppendError> {
    let id = event_id.ok_or(MeasuredAppendError::EventId)?;
    let next = measured_prepare_endpoint(previous, 1);
    let sequence = signed_count(next).ok_or(MeasuredAppendError::Sequence)?;
    Ok((id, sequence))
}

#[cfg_attr(verus_keep_ghost, verus_spec(open =>
    ensures measured_publication_opening_rule(write, sequence, open)
))]
pub fn measured_publication_opening(write: MeasuredPublicationWrite, sequence: u64) -> bool {
    matches!(write, MeasuredPublicationWrite::Fact) && sequence == 0
}
