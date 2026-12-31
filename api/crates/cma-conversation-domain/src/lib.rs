//! Pure Agent conversation rules.

#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

pub mod checkpoint;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attachment_spec.rs");

/// Rule — A share qualifies only when it is ViewWrite, its exact identity and revision were used for access, and the caller accepted its link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_write_link(view_write, share_id, revision, accepted_link, selected@, result)))]
pub fn is_attachment_write_link(
    view_write: bool,
    share_id: &str,
    revision: u64,
    accepted_link: bool,
    selected: &[(&str, u64)],
) -> bool {
    view_write
        && selected.iter().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures result == (choice.0@ == share_id@ && choice.1 == revision)))]
            |choice| choice.0 == share_id && choice.1 == revision,
        )
        && accepted_link
}

/// Each tuple is one share's ViewWrite flag, ID, revision and accepted-link
/// membership for the caller. Selected pairs come from the access decision.
///
/// Rule — Upload requires ManageSharing authority or a qualifying link in the authorized snapshot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attachment_upload(owns_home, shares@, selected@, result)))]
pub fn allows_attachment_upload(
    owns_home: bool,
    shares: &[(bool, &str, u64, bool)],
    selected: &[(&str, u64)],
) -> bool {
    let linked_write = shares.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(result: bool => ensures attachment_write_link(share.0, share.1, share.2, share.3, selected@, result)))]
        |share| is_attachment_write_link(share.0, share.1, share.2, share.3, selected),
    );
    owns_home || linked_write
}

#[cfg(verus_keep_ghost)]
include!("checkpoint_spec.rs");

/// The latest message tuple carries the Agent role, nonempty content flag and
/// message sequence. None refuses the transition. An accepted result carries
/// whether a gap turns completion into failure, and the optional (turn
/// sequence, answer sequence) pair.
///
/// Rule — Finish only the matching active owner turn. A gap makes completion fail. Only gap-free completion with a nonempty latest Agent message publishes an answer, using zero for an absent message sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures checkpoint_turn_result(sequence, active_turn, owner_seen, completed, gap_frames, latest_message, result)))]
pub fn checkpoint_turn_completion(
    sequence: u64,
    active_turn: Option<u64>,
    owner_seen: bool,
    completed: bool,
    gap_frames: u64,
    latest_message: (bool, bool, Option<u64>),
) -> Option<(bool, Option<(u64, u64)>)> {
    if !matches!(active_turn, Some(active) if active == sequence) || !owner_seen {
        return None;
    }
    let gap_failed = completed && gap_frames != 0;
    let (agent_message, nonempty, message_sequence) = latest_message;
    let answer = if completed && gap_frames == 0 && agent_message && nonempty {
        Some((sequence, message_sequence.unwrap_or(0)))
    } else {
        None
    };
    Some((gap_failed, answer))
}

mod agent_log_publication;
pub use agent_log_publication::AgentLogPublicationIdentity;

mod sequence;
pub use sequence::{forgotten_resource, next_log_sequence, observe_log_sequence, Sequences};

mod agent_reply_preview;
pub use agent_reply_preview::{
    finish_reply_preview, normalize_reply_preview, reply_preview_step, AgentReplyPreview,
    AssistantReplyPreview, ReplyPreviewStep,
};

pub mod agent_browser_control;

mod agent_interface_capabilities;
pub use agent_interface_capabilities::{
    project_agent_interface_capabilities, AgentInterfaceCapabilities,
    AgentInterfaceCapabilitySource,
};

mod title_sanitize;
pub use title_sanitize::{
    is_decorative_symbol, is_ornament, is_wrapper_pair, sanitized_title, title_control,
    title_has_visible_text, title_hash, title_line_break, title_markdown_prefix,
    title_markdown_suffix, title_stable, title_wrapper_bounds,
};

pub mod task_template;

mod scalar_count;
pub use scalar_count::bounded_scalar_count;

pub mod agent_environment;

pub mod suggestion_quality;
pub mod suggestions;

pub mod message_feedback {
    mod reasons;
    pub use reasons::{
        feedback_comment_fits, feedback_next_version, feedback_reason_step,
        feedback_reasons_distinct, feedback_request_id_valid, same_feedback_reason,
        FeedbackDetails, FeedbackReason, FeedbackReasonRefusal, FeedbackReasonRequest,
        FeedbackReasonStep, FeedbackVersionExhausted, MessageVote,
    };
}

pub mod agent_log_event;
pub mod agent_output_index;
pub mod agent_usage;
pub mod attachment_admission;
pub mod cancellation_record;
pub mod capacity_settlement;
pub mod capture_replay;
pub mod capture_window;
pub mod certified_approvals;
pub mod checkpoint_log;
pub mod command_evidence;
pub mod delivery_evidence;
pub mod dispatch_evidence;
pub mod feedback_page;
pub mod fold_custody;
pub mod lifecycle_report;
pub mod lifecycle_states;
pub mod live_fragment_text;
pub mod log_projection;
pub mod log_replay;
pub mod message_checkpoint;
pub mod mutation_admission;
pub mod mutation_purpose;
pub mod observed_metadata;
pub mod output_binding;
pub mod output_commit;
pub mod output_evidence;
pub mod output_pages;
pub mod pending_approvals;
pub mod projected_queue;
pub mod prompt_progress;
pub mod queued_dispatch_recovery;
pub mod queued_promotion;
pub mod read_admission;
pub mod read_authority;
pub mod read_custody;
pub mod read_evidence;
pub mod receipt_position;
pub mod recheck_pace;
pub mod replay_bounds;
pub mod response_control;
pub mod response_source;
pub mod semantic_output;
pub mod source_cache;
pub mod stale_settlement;
pub mod task_activity;
pub mod task_progress;
pub mod text_chunk;
pub mod title_custody;
pub mod title_effect_claim;
pub mod title_effect_intent;
pub mod title_transcript;
pub mod transcript_page;
pub mod transcript_records;
pub mod transcript_rows;
pub mod turn_custody;
pub mod turn_points;
