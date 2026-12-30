//! Deterministic choices made before writing a measured publication.

use super::{
    freeze::MeasuredPublication,
    preparation::incarnation,
    records::{FactHead, MeasuredStream},
};
use crate::sandbox_metrics::BindingKind;
use crate::usage_export::{
    measured_preparation_rules::incarnation_matches,
    measured_publish_rules::{
        measured_head_matches, measured_input_unchanged, measured_position_update,
        measured_publish_action, MeasuredHead, MeasuredPositions,
    },
    measured_selection::measured_window,
};

pub use crate::usage_export::measured_publish_rules::{PublicationAction, PublicationWrite};

// formal: core — Decoded Serde heads supply predecessor coordinates and resources. measured_head_matches, measured_input_unchanged and measured_publish_action govern custody and effects. | measured_usage::measured_publication_chooses_effects_after_predecessor
pub fn publication_action(
    actual: Option<&FactHead>,
    publication: &MeasuredPublication,
    advance: bool,
) -> Option<PublicationAction> {
    let expected = publication.manifest.input.predecessor.as_ref();
    let same_resource = match (actual, expected) {
        (Some(a), Some(b)) => {
            incarnation_matches(
                incarnation(&a.resource, BindingKind::Compute),
                incarnation(&b.resource, BindingKind::Compute),
            ) && incarnation_matches(
                incarnation(&a.resource, BindingKind::Home),
                incarnation(&b.resource, BindingKind::Home),
            )
        }
        _ => false,
    };
    measured_publish_action(
        measured_head_matches(
            actual.map(head_fields),
            expected.map(head_fields),
            same_resource,
        ),
        measured_input_unchanged(
            actual.map(|head| head.input_digest.as_str()),
            publication.result_digest.as_deref(),
        ),
        publication.manifest.hold.is_some(),
        advance,
    )
}

// formal: no decision — Borrow the six retained head coordinates.
fn head_fields(head: &FactHead) -> MeasuredHead<'_> {
    MeasuredHead {
        fact: &head.fact_id,
        revision: head.revision,
        event: &head.event_id,
        digest: &head.digest,
        evidence: &head.evidence_id,
        input: &head.input_digest,
    }
}

// formal: core — Retained Serde stream fields and the caller's bounded minute endpoint feed measured_position_update. measured_window supplies the retention floor. | measured_usage::measured_publication_preserves_replay_progress
pub fn advance_positions(stream: &mut MeasuredStream, replay: bool, minute_end: u64, now: u64) {
    let (_, oldest) = measured_window(now);
    let result = measured_position_update(
        MeasuredPositions {
            next: stream.next_minute,
            replay: stream.replay_minute,
            replay_turn: stream.replay_turn,
        },
        replay,
        minute_end,
        stream.capture_start.max(oldest),
    );
    stream.next_minute = result.next;
    stream.replay_minute = result.replay;
    stream.replay_turn = result.replay_turn;
}
