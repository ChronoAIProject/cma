mod title_fold_client;
mod title_transcript_client;
mod retained_queued_input_client;

use cma_conversation_domain::{
    allows_attachment_upload, allows_snapshot_attachment_upload, attachment_upload,
    attachment_write_link, is_attachment_write_link, snapshot_attachment_candidate,
};
use cma_types::{resource_access::ResourceShare, SubjectId};
use vstd::prelude::*;

verus! {

pub fn check_deliverable_status_wire(status: cma_conversation_domain::DeliverableStatus) {
    use cma_conversation_domain::{deliverable_status_wire, DeliverableStatus::*};
    let selected = deliverable_status_wire(status);
    let retained = deliverable_status_wire(VersionChanged);
    let failed = deliverable_status_wire(Unavailable);
    let ghost fits = selected.0 < 9 && (selected.0 == 3) == (status is VersionChanged);
    assert(fits && retained.0 == 3 && retained.1@ == "version_changed"@ && failed.0 == 8 && failed.1@ == "unavailable"@); // checks deliverable_status_wire_result with check_deliverable_status_wire in deliverable_status_keeps_every_wire_label
}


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

pub fn check_snapshot_attachment_upload(
    selected: &[(String, u64)], subject: &SubjectId,
    singleton: &[ResourceShare], last_match: &[ResourceShare], first_match: &[ResourceShare],
    no_match: &[ResourceShare],
)
    requires
        singleton@.len() == 1,
        snapshot_attachment_candidate(&singleton@[0], selected@, subject),
        last_match@.len() == 2,
        !snapshot_attachment_candidate(&last_match@[0], selected@, subject),
        snapshot_attachment_candidate(&last_match@[1], selected@, subject),
        first_match@.len() == 2,
        snapshot_attachment_candidate(&first_match@[0], selected@, subject),
        !snapshot_attachment_candidate(&first_match@[1], selected@, subject),
        no_match@.len() == 2,
        !snapshot_attachment_candidate(&no_match@[0], selected@, subject),
        !snapshot_attachment_candidate(&no_match@[1], selected@, subject),
{
    let empty = allows_snapshot_attachment_upload(false, &[], selected, subject);
    let owner = allows_snapshot_attachment_upload(true, &[], selected, subject);
    let single = allows_snapshot_attachment_upload(false, singleton, selected, subject);
    let last = allows_snapshot_attachment_upload(false, last_match, selected, subject);
    let first = allows_snapshot_attachment_upload(false, first_match, selected, subject);
    let none = allows_snapshot_attachment_upload(false, no_match, selected, subject);
    assert(!empty && owner && single && last && first && !none); // checks snapshot_attachment_upload with check_snapshot_attachment_upload in snapshot_authority_keeps_all_selected_revisions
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

mod feedback_client;

include!("message_checkpoint_client.rs");

mod capture_window_client;

include!("output_index_client.rs");

mod capture_advance_client;

mod output_change_rules_client;

mod published_text_client;

mod conversation_capture_client;

mod checkpoint_output_client;

mod reopen_guard_client;

mod retained_model_client;

mod retained_native_id_client;

mod queued_input_rules_client;

mod turn_fact_rules_client;

