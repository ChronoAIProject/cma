use crate::agent_log_codec::turn::StoredOrdinal;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("suffix_rules_spec.rs");

/// Charge the creation point and preceding proof reads to the fixed suffix allowance.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_limit_rule(max, proof_reads, result),
))]
pub fn suffix_limit(max: usize, proof_reads: usize) -> usize {
    max.saturating_sub(1).saturating_sub(proof_reads)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuffixEvent<'a> {
    Terminal(u64),
    Message,
    Start(u64),
    Opened {
        conversation: &'a str,
        generation: u64,
    },
    Lifecycle,
    Created,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuffixStep {
    Boundary,
    Corrupt,
    Enter(u64),
    Message(u64),
    ValidateStart,
    Keep,
}

/// Walk in reverse, requiring one Idle boundary before returning a verified reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_step_rule(position, turn, verified_start, event, result),
))]
pub fn suffix_step(
    position: u64,
    turn: Option<u64>,
    verified_start: bool,
    event: SuffixEvent<'_>,
) -> SuffixStep {
    match event {
        SuffixEvent::Terminal(source_turn) => {
            if source_turn == 0 || source_turn >= position {
                SuffixStep::Corrupt
            } else if verified_start {
                SuffixStep::Boundary
            } else if turn.is_none() {
                SuffixStep::Enter(source_turn)
            } else {
                SuffixStep::Corrupt
            }
        }
        SuffixEvent::Message => match turn {
            Some(turn) if turn < position => SuffixStep::Message(turn),
            _ => SuffixStep::Corrupt,
        },
        SuffixEvent::Start(source_turn) if turn == Some(position) && source_turn == position => {
            SuffixStep::ValidateStart
        }
        SuffixEvent::Start(_) | SuffixEvent::Created => SuffixStep::Corrupt,
        SuffixEvent::Opened {
            conversation,
            generation,
        } if verified_start && !conversation.is_empty() && generation > 0 => SuffixStep::Boundary,
        SuffixEvent::Opened { .. } | SuffixEvent::Lifecycle => {
            if turn.is_some() {
                SuffixStep::Corrupt
            } else {
                SuffixStep::Keep
            }
        }
        SuffixEvent::Other => SuffixStep::Keep,
    }
}

/// An indexed event keeps its original closing Turn or the currently enclosing Turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_membership_rule(event, turn, recorded, result),
))]
pub fn membership_matches(event: &SuffixEvent<'_>, turn: Option<u64>, recorded: u64) -> bool {
    match event {
        SuffixEvent::Terminal(original) => *original == recorded,
        _ => turn == Some(recorded),
    }
}

/// Refuse any gap, foreign Agent or unparsable timestamp in the suffix scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_row_rule(agent, stored, expected, sequence, timestamp, result),
))]
pub fn suffix_row(
    agent: &str,
    stored: &str,
    expected: u64,
    sequence: u64,
    timestamp: bool,
) -> bool {
    agent == stored && expected == sequence && timestamp
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplyAction<Reply> {
    Retain(Reply),
    Normalize,
}

/// The first usable message in descending order remains the reply.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_reply_action_rule(previous, result),
))]
pub fn reply_action<Reply>(previous: Option<Reply>) -> ReplyAction<Reply> {
    match previous {
        Some(reply) => ReplyAction::Retain(reply),
        None => ReplyAction::Normalize,
    }
}

/// Retain a row for replay only while an enclosing Turn is known.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_replay_row_rule(turn, row, result),
))]
pub fn replay_row<Row>(turn: Option<u64>, row: Row) -> Option<Row> {
    match turn {
        Some(_) => Some(row),
        None => None,
    }
}

/// A row with any stored ordinal must name its Turn. `recorded` is `None` when it names none.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_suffix_row_membership_rule(ordinal, event, turn, recorded, result),
))]
pub fn row_membership(
    ordinal: StoredOrdinal,
    event: &SuffixEvent<'_>,
    turn: Option<u64>,
    recorded: Option<u64>,
) -> bool {
    match (ordinal, recorded) {
        (StoredOrdinal::Missing | StoredOrdinal::Null, _) => true,
        (_, Some(recorded)) => membership_matches(event, turn, recorded),
        (_, None) => false,
    }
}
