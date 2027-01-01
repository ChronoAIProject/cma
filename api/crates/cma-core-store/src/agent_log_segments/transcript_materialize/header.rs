#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("header_spec.rs");

/// Select the first original row with the requested coordinate.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_source_index_rule(positions@, requested, result),
))]
pub fn source_index(positions: &[u64], requested: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= positions.len(),
            forall|earlier: int| 0 <= earlier < index ==> #[trigger] positions@[earlier] != requested,
        decreases positions.len() - index,
    ))]
    while index < positions.len() {
        if positions[index] == requested {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Start<'a> {
    pub sequence: u64,
    pub at: &'a str,
    pub origin: Option<&'a str>,
    pub model: Option<&'a str>,
}

/// Bind an original TurnStarted row to all of the stored start facts.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_start_matches_rule(expected, observed, result),
))]
pub fn start_matches(expected: Start<'_>, observed: Start<'_>) -> bool {
    let origin_matches = match (expected.origin, observed.origin) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    let model_matches = match (expected.model, observed.model) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    expected.sequence == observed.sequence
        && expected.at == observed.at
        && origin_matches
        && model_matches
}

/// Metadata must belong to the same original turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_metadata_matches_rule(turn, observed, result),
))]
pub fn metadata_matches(turn: u64, observed: u64) -> bool {
    turn == observed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Ending<'a> {
    Completed,
    Failed { class: &'a str, detail: &'a str },
    Interrupted,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct End<'a> {
    pub at: &'a str,
    pub ending: Ending<'a>,
}

/// Check terminal evidence, preserving the historical lost-frame failure projection.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_terminal_matches_rule(turn, observed_turn, expected, observed, source_completed, lost_frames, result),
))]
pub fn terminal_matches(
    turn: u64,
    observed_turn: u64,
    expected: End<'_>,
    observed: End<'_>,
    source_completed: bool,
    lost_frames: u64,
) -> bool {
    if turn != observed_turn || expected.at != observed.at {
        return false;
    }
    match (observed.ending, expected.ending) {
        (Ending::Completed, Ending::Completed) => source_completed,
        (Ending::Completed, Ending::Failed { .. }) => source_completed && lost_frames > 0,
        (
            Ending::Failed { class, detail },
            Ending::Failed {
                class: expected,
                detail: expected_detail,
            },
        ) => class == expected && detail == expected_detail,
        (Ending::Interrupted, Ending::Interrupted) => true,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Visibility {
    pub metadata: bool,
    pub active: bool,
    pub echo_owner: bool,
}

/// Project only facts visible through the requested watermark.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures transcript_visibility_rule(metadata, ending, watermark, owner, turn, result),
))]
pub fn visibility(
    metadata: Option<u64>,
    ending: Option<u64>,
    watermark: u64,
    owner: u64,
    turn: u64,
) -> Visibility {
    Visibility {
        metadata: matches!(metadata, Some(position) if position <= watermark),
        active: matches!(ending, Some(position) if position > watermark),
        echo_owner: owner < turn,
    }
}
