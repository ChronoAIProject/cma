use cma_core_store::snapshot_sandbox_read::rules::{renewal_notice_result, renewal_notice_target, snapshot_uses_batch};
use vstd::prelude::*;

verus! {
    pub fn standalone_batch_flag_cannot_change_the_individual_read() {
        let both = snapshot_uses_batch(true, true);
        let lacks_snapshot = snapshot_uses_batch(false, true);
        let lacks_batch = snapshot_uses_batch(true, false);
        assert(both && !lacks_snapshot && !lacks_batch); // checks snapshot_batch_rule as snapshot-sandbox-read-batch with snapshot_sandbox_read_client::standalone_batch_flag_cannot_change_the_individual_read in snapshot_sandbox_read::batch_requires_the_existing_snapshot_and_batch_switches
    }

pub fn only_a_visible_notice_reads_approval() {
    let visible = renewal_notice_target(true, 7u8);
    let hidden = renewal_notice_target(false, 7u8);
    assert(visible == Some(7u8) && hidden is None); // checks renewal_notice_target_rule with snapshot_sandbox_read_client::only_a_visible_notice_reads_approval in snapshot_sandbox_read::renewal_notices_keep_visibility_and_the_approval_answer
}

pub fn only_a_hidden_notice_has_no_approval_read() {
    let hidden = renewal_notice_result::<u8, u8>(None);
    let present = renewal_notice_result(Some(Ok::<_, u8>(Some(7u8))));
    let absent = renewal_notice_result(Some(Ok::<Option<u8>, u8>(None)));
    let refused = renewal_notice_result::<u8, u8>(Some(Err(9u8)));
    assert(hidden == Ok::<_, u8>((false, None)) && present == Ok::<_, u8>((true, Some(7u8))) && absent == Ok::<_, u8>((true, None)) && refused == Err::<(bool, Option<u8>), u8>(9u8)); // checks renewal_notice_result_rule with snapshot_sandbox_read_client::only_a_hidden_notice_has_no_approval_read in snapshot_sandbox_read::renewal_notices_keep_visibility_and_the_approval_answer
}

}
