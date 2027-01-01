use cma_conversation_domain::{allows_attachment_upload, is_attachment_write_link};

#[path = "boundary/agent_output_index.rs"]
mod agent_output_index;
#[path = "boundary/capture_advance.rs"]
mod capture_advance;
#[path = "boundary/capture_window.rs"]
mod capture_window;
#[path = "boundary/checkpoint_output.rs"]
mod checkpoint_output;
#[path = "boundary/conversation_capture.rs"]
mod conversation_capture;
#[path = "boundary/feedback.rs"]
mod feedback;
#[path = "boundary/message_checkpoint.rs"]
mod message_checkpoint;
#[path = "boundary/output_change_rules.rs"]
mod output_change_rules;
#[path = "boundary/published_text.rs"]
mod published_text;
#[path = "boundary/reopen_guard.rs"]
mod reopen_guard;
#[path = "boundary/turn_fact_rules.rs"]
mod turn_fact_rules;

#[path = "boundary/message_checkpoint.rs"]
mod message_checkpoint;

#[path = "boundary/checkpoint_output.rs"]
mod checkpoint_output;

#[path = "boundary/capture_window.rs"]
mod capture_window;

#[path = "boundary/conversation_capture.rs"]
mod conversation_capture;

#[path = "boundary/reopen_guard.rs"]
mod reopen_guard;

#[path = "boundary/agent_output_index.rs"]
mod agent_output_index;

#[path = "boundary/capture_advance.rs"]
mod capture_advance;

#[path = "boundary/output_change_rules.rs"]
mod output_change_rules;

#[path = "boundary/published_text.rs"]
mod published_text;

#[path = "boundary/queued_input_rules.rs"]
mod queued_input_rules;

#[path = "boundary/turn_fact_rules.rs"]
mod turn_fact_rules;

#[path = "boundary/checkpoint_turn.rs"]
mod checkpoint_turn;

#[path = "boundary/checkpoint_transition.rs"]
mod checkpoint_transition;

#[path = "boundary/title_fold.rs"]
mod title_fold;

#[path = "boundary/title_transcript.rs"]
mod title_transcript;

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

#[test]
fn deliverable_status_keeps_every_wire_label() {
    use cma_conversation_domain::DeliverableStatus::*;

    for (status, encoded, index) in [
        (Ready, r#""ready""#, 0),
        (Unchecked, r#""unchecked""#, 1),
        (Changed, r#""changed""#, 2),
        (VersionChanged, r#""version_changed""#, 3),
        (Missing, r#""missing""#, 4),
        (Denied, r#""denied""#, 5),
        (NotReady, r#""not_ready""#, 6),
        (TooLarge, r#""too_large""#, 7),
        (Unavailable, r#""unavailable""#, 8),
    ] {
        assert_eq!(serde_json::to_string(&status).unwrap(), encoded);
        assert_eq!(cma_conversation_domain::deliverable_status_wire(status), (index, encoded.trim_matches('"')));
    }
}
