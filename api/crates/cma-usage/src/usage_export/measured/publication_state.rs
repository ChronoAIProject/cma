//! Deterministic choices made before writing a measured publication.

use super::{
    freeze::MeasuredPublication,
    records::{FactHead, MeasuredStream},
};
use crate::usage_export::{
    measured_publish_rules::{
        measured_position_update, measured_publish_action, MeasuredPositions,
    },
    measured_selection::measured_window,
};

pub use crate::usage_export::measured_publish_rules::{PublicationAction, PublicationWrite};

// formal: core — Publish only against the exact decoded BSON predecessor and compare its digest with the proposed result. measured_publish_action proves the write choices. | measured_usage::measured_publication_chooses_effects_after_predecessor
pub fn publication_action(
    actual: Option<&FactHead>,
    publication: &MeasuredPublication,
    advance: bool,
) -> Option<PublicationAction> {
    measured_publish_action(
        actual == publication.manifest.input.predecessor.as_ref(),
        actual.is_some_and(|head| Some(&head.input_digest) == publication.result_digest.as_ref()),
        publication.manifest.hold.is_some(),
        advance,
    )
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
