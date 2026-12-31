//! What one committed log row means for an Agent's turn, title, queue and native conversation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod event_followups;
mod event_plans;
mod publication;
mod retained_text;
mod source_checks;
mod turn_facts;

pub use event_followups::{
    plan_gap_projection, plan_queued_origin_effects, select_usage_target, valid_issued_steering,
    valid_metadata_count, valid_metadata_pair, valid_turn_metadata_target, GapProjection,
    QueuedOriginEffect, UsageTarget,
};
pub use event_plans::{
    plan_agent_message_projection, plan_owner_projection, plan_terminal_projection,
    plan_turn_title, AgentMessageProjection, OwnerProjection, TerminalLogKind, TerminalProjection,
    TerminalProjectionOutcome, TurnTitleProjection,
};
pub use publication::{
    valid_publication_head, valid_publication_stamps, PublicationHead, MAX_PUBLICATION_ROWS,
};
pub use retained_text::{valid_retained_model, valid_retained_native_id};
pub use source_checks::{
    failed_turn_prewrite, plan_native_retirement, plan_response_evidence, select_native_projection,
    select_response_turn, valid_completed_projection, valid_generation_projection,
    valid_native_open_generation, valid_observed_position, valid_observed_source,
    valid_pending_prewrite_position, valid_pending_prewrite_source, valid_projection_followups,
    valid_projection_head, valid_steering_successor, NativeProjection, NativeRetirement,
    PrewriteEvidence, ProjectionHead, ResponseEvidenceEffect, ResponseEvidenceEvent, ResponseTurn,
};
pub use turn_facts::{
    final_turn_answer, valid_response_fact_positions, valid_turn_fact_positions,
    validate_turn_fact_evidence, ResponseFactPositions, TurnFactEvidence, TurnFactOutcome,
    TurnFactPositions, TurnFactValidation,
};

/// Retained first-message fields that govern setup-only title selection.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FirstMessageProjection {
    pub is_task: bool,
    pub turn_sequence: Option<u64>,
}
