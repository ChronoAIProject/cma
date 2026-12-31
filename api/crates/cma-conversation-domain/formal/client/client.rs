use cma_conversation_domain::{
    allows_attachment_upload, attachment_upload, attachment_write_link, is_attachment_write_link,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_attachment_write_link(
    view_write: bool,
    share_id: &str,
    revision: u64,
    accepted_link: bool,
    selected: &[(&str, u64)],
) {
    let ghost exact = exists |i: int| 0 <= i < selected@.len()
        && (#[trigger] selected@[i]).0@ == share_id@ && selected@[i].1 == revision;
    let actual = is_attachment_write_link(view_write, share_id, revision, accepted_link, selected);
    assert(actual == (view_write && exact && accepted_link)); // checks attachment_write_link with check_attachment_write_link in exact_accepted_write_link
}

pub fn check_attachment_upload(
    owns_home: bool,
    shares: &[(bool, &str, u64, bool)],
    selected: &[(&str, u64)],
) {
    let ghost linked_write = exists |i: int| 0 <= i < shares@.len() && {
        let share = #[trigger] shares@[i];
        share.0 && share.3 && exists |j: int| 0 <= j < selected@.len()
            && (#[trigger] selected@[j]).0@ == share.1@ && selected@[j].1 == share.2
    };
    let actual = allows_attachment_upload(owns_home, shares, selected);
    assert(actual == (owns_home || linked_write)); // checks attachment_upload with check_attachment_upload in owner_or_accepted_write_link
}

pub proof fn attachment_boundaries() {
    let one = seq![("link", 8u64)];
    assert(one[0] == ("link", 8u64));
    assert(attachment_write_link(true, "link", 8, true, one, true));
    assert(attachment_write_link(false, "link", 8, true, one, false));
    assert(attachment_write_link(true, "link", 7, true, one, false));
    assert(attachment_write_link(true, "link", 8, false, one, false));
    assert(attachment_write_link(true, "link", 8, true, seq![], false));
    assert(attachment_upload(false, seq![], seq![], false));
    assert(attachment_upload(true, seq![], seq![], true));
    let good = (true, "link", 8u64, true);
    let stale = (true, "link", 7u64, true);
    let view = (false, "link", 8u64, true);
    let unaccepted = (true, "link", 8u64, false);
    let mixed = seq![stale, view, good];
    assert(mixed[2] == good);
    assert(one[0] == ("link", 8u64));
    assert(attachment_upload(false, mixed, one, true));
    let rejected = seq![stale, view, unaccepted];
    assert(rejected[0] == stale && rejected[1] == view && rejected[2] == unaccepted);
    assert forall |i: int| 0 <= i < rejected.len() implies
        !cma_conversation_domain::qualifying_link(rejected[i], one) by {
        if i == 0 {
            assert(rejected[i] == stale);
        } else if i == 1 {
            assert(rejected[i] == view);
        } else {
            assert(rejected[i] == unaccepted);
        }
    }
    assert(attachment_upload(false, rejected, one, false));
}

}

include!("checkpoint_client.rs");
include!("checkpoint_transition.rs");

include!("sequence_client.rs");

include!("reply_preview_client.rs");

include!("agent_interface_capabilities_client.rs");

include!("title_sanitize_client.rs");

include!("task_template_client.rs");

include!("agent_environment_client.rs");

include!("suggestion_quality_client.rs");

include!("message_feedback_client.rs");

include!("agent_log_client.rs");

include!("output_index_client.rs");

include!("suggestions_client.rs");

include!("queued_dispatch_client.rs");

include!("message_checkpoint_client.rs");

include!("agent_usage_client.rs");

include!("log_projection_client.rs");

include!("title_custody_client.rs");

include!("committed_reads_client.rs");

include!("output_reads_client.rs");

include!("session_bounds_client.rs");

include!("command_evidence_client.rs");

include!("admission_client.rs");

include!("evidence_client.rs");

include!("progress_client.rs");

include!("control_client.rs");

include!("delivery_client.rs");

include!("replay_client.rs");

include!("observed_client.rs");

include!("visible_client.rs");

include!("prompt_client.rs");

include!("purpose_client.rs");

include!("custody_client.rs");
