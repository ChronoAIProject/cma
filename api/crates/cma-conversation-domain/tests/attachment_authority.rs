use cma_conversation_domain::{allows_attachment_upload, is_attachment_write_link};

#[test]
fn exact_accepted_write_link() {
    for (view_write, selected_revision, accepted_link, expected) in [
        (false, false, false, false),
        (false, false, true, false),
        (false, true, false, false),
        (false, true, true, false),
        (true, false, false, false),
        (true, false, true, false),
        (true, true, false, false),
        (true, true, true, true),
    ] {
        let selected = if selected_revision {
            &[("link", 8)][..]
        } else {
            &[("link", 7)][..]
        };
        assert_eq!(
            is_attachment_write_link(view_write, "link", 8, accepted_link, selected),
            expected,
        );
    }
    for (id, revision, selected, expected) in [
        ("Link", 8, &[("link", 8)][..], false),
        (" link", 8, &[("link", 8)][..], false),
        ("link ", 8, &[("link", 8)][..], false),
        ("link", 8, &[("link", 7), ("other", 8)][..], false),
        (
            "link",
            8,
            &[("link", 7), ("other", 8), ("link", 8)][..],
            true,
        ),
        (
            "link",
            8,
            &[("link", 7), ("link", 8), ("other", 8)][..],
            true,
        ),
        ("", 0, &[("", 0)][..], true),
        ("café", 8, &[("café", 8)][..], true),
        ("café", 8, &[("cafe\u{301}", 8)][..], false),
        ("link", u64::MAX, &[("link", u64::MAX)][..], true),
        ("link", 0, &[("link", u64::MAX)][..], false),
        ("link", 8, &[][..], false),
    ] {
        assert_eq!(
            is_attachment_write_link(true, id, revision, true, selected),
            expected,
        );
    }
}

#[test]
fn owner_or_accepted_write_link() {
    let selected = [("write", 3), ("view", 7), ("unaccepted", 2)];
    let good = (true, "write", 3, true);
    let stale = (true, "write", 4, true);
    let view = (false, "view", 7, true);
    let unaccepted = (true, "unaccepted", 2, false);
    let unknown = (true, "unknown", 3, true);
    for (owns_home, shares, expected) in [
        (false, &[][..], false),
        (true, &[][..], true),
        (false, &[good][..], true),
        (true, &[good][..], true),
        (false, &[stale, view, unaccepted][..], false),
        (false, &[unknown, view, good][..], true),
        (false, &[unknown, good, view][..], true),
        (false, &[good, view, unknown][..], true),
        (true, &[stale, view, unaccepted][..], true),
    ] {
        assert_eq!(
            allows_attachment_upload(owns_home, shares, &selected),
            expected
        );
    }
    assert!(!allows_attachment_upload(false, &[good], &[]));
}

#[path = "boundary/checkpoint_turn.rs"]
mod checkpoint_turn;

#[path = "boundary/checkpoint_transition.rs"]
mod checkpoint_transition;

#[path = "boundary/sequence.rs"]
mod sequence;

#[path = "boundary/reply_preview.rs"]
mod reply_preview;

#[path = "boundary/agent_interface_capabilities.rs"]
mod agent_interface_capabilities;

#[path = "boundary/title_edges.rs"]
mod title_edges;
#[path = "boundary/title_sanitize.rs"]
mod title_sanitize;

#[path = "boundary/task_template.rs"]
mod task_template;

#[path = "boundary/agent_environment.rs"]
mod agent_environment;

#[path = "boundary/suggestion_quality.rs"]
mod suggestion_quality;

#[path = "boundary/message_feedback.rs"]
mod message_feedback;

#[path = "boundary/agent_log.rs"]
mod agent_log;
#[path = "boundary/agent_output_index.rs"]
mod agent_output_index;

#[path = "boundary/agent_usage.rs"]
mod agent_usage;
#[path = "boundary/log_projection.rs"]
mod log_projection;
#[path = "boundary/message_checkpoint.rs"]
mod message_checkpoint;
#[path = "boundary/pending_approvals.rs"]
mod pending_approvals;

#[path = "boundary/attachment_admission.rs"]
mod attachment_admission;
#[path = "boundary/cancellation_record.rs"]
mod cancellation_record;
#[path = "boundary/capacity_settlement.rs"]
mod capacity_settlement;
#[path = "boundary/capture_replay.rs"]
mod capture_replay;
#[path = "boundary/capture_window.rs"]
mod capture_window;
#[path = "boundary/certified_approvals.rs"]
mod certified_approvals;
#[path = "boundary/checkpoint_log.rs"]
mod checkpoint_log;
#[path = "boundary/command_evidence.rs"]
mod command_evidence;
#[path = "boundary/delivery_evidence.rs"]
mod delivery_evidence;
#[path = "boundary/dispatch_evidence.rs"]
mod dispatch_evidence;
#[path = "boundary/feedback_page.rs"]
mod feedback_page;
#[path = "boundary/fold_custody.rs"]
mod fold_custody;
#[path = "boundary/lifecycle_report.rs"]
mod lifecycle_report;
#[path = "boundary/live_fragment_text.rs"]
mod live_fragment_text;
#[path = "boundary/log_replay.rs"]
mod log_replay;
#[path = "boundary/mutation_admission.rs"]
mod mutation_admission;
#[path = "boundary/mutation_purpose.rs"]
mod mutation_purpose;
#[path = "boundary/observed_metadata.rs"]
mod observed_metadata;
#[path = "boundary/output_binding.rs"]
mod output_binding;
#[path = "boundary/output_commit.rs"]
mod output_commit;
#[path = "boundary/output_evidence.rs"]
mod output_evidence;
#[path = "boundary/output_pages.rs"]
mod output_pages;
#[path = "boundary/projected_queue.rs"]
mod projected_queue;
#[path = "boundary/prompt_progress.rs"]
mod prompt_progress;
#[path = "boundary/queued_dispatch.rs"]
mod queued_dispatch;
#[path = "boundary/queued_promotion.rs"]
mod queued_promotion;
#[path = "boundary/read_admission.rs"]
mod read_admission;
#[path = "boundary/read_authority.rs"]
mod read_authority;
#[path = "boundary/read_custody.rs"]
mod read_custody;
#[path = "boundary/read_evidence.rs"]
mod read_evidence;
#[path = "boundary/receipt_position.rs"]
mod receipt_position;
#[path = "boundary/recheck_pace.rs"]
mod recheck_pace;
#[path = "boundary/replay_bounds.rs"]
mod replay_bounds;
#[path = "boundary/response_control.rs"]
mod response_control;
#[path = "boundary/response_source.rs"]
mod response_source;
#[path = "boundary/semantic_output.rs"]
mod semantic_output;
#[path = "boundary/source_cache.rs"]
mod source_cache;
#[path = "boundary/stale_settlement.rs"]
mod stale_settlement;
#[path = "boundary/suggestions.rs"]
mod suggestions;
#[path = "boundary/task_activity.rs"]
mod task_activity;
#[path = "boundary/task_progress.rs"]
mod task_progress;
#[path = "boundary/text_chunk.rs"]
mod text_chunk;
#[path = "boundary/title_custody.rs"]
mod title_custody;
#[path = "boundary/title_effect_claim.rs"]
mod title_effect_claim;
#[path = "boundary/title_transcript.rs"]
mod title_transcript;
#[path = "boundary/transcript_page.rs"]
mod transcript_page;
#[path = "boundary/transcript_records.rs"]
mod transcript_records;
#[path = "boundary/transcript_rows.rs"]
mod transcript_rows;
#[path = "boundary/turn_custody.rs"]
mod turn_custody;
#[path = "boundary/turn_points.rs"]
mod turn_points;
