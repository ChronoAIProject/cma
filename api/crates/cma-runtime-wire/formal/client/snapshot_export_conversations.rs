use cma_runtime_wire::home_snapshot_export::{
    snapshot_export_conversations_match, HomeSnapshotConversationIdentity, HomeSnapshotExportConversation,
};
use vstd::prelude::*;

verus! {

pub fn check_snapshot_export_conversations(
    observed: &[HomeSnapshotExportConversation],
    expected: &[HomeSnapshotConversationIdentity],
) {
    let actual = snapshot_export_conversations_match(observed, expected);
    let ghost discrepancy = exists |i: int| 0 <= i < observed@.len() && i < expected@.len() && {
        let got = #[trigger] observed@[i];
        let want = expected@[i];
        let digest = vstd::utf8::encode_utf8(got.archive_sha256@);
        got.identity.agent_id@ != want.agent_id@ || got.identity.conversation_id@ != want.conversation_id@
            || digest.len() != 64
            || (exists |j: int| 0 <= j < digest.len()
                && !(b'0' <= #[trigger] digest[j] <= b'9' || b'a' <= digest[j] <= b'f'))
    };
    assert(!actual == (observed@.len() != expected@.len() || discrepancy)); // checks snapshot_export_conversations_rule with snapshot_export_conversations::check_snapshot_export_conversations in snapshot_export_receipt::snapshot_export_receipt_checks_bound_digest_finality_and_order
    let empty: &[HomeSnapshotExportConversation] = &[];
    let no_requests: &[HomeSnapshotConversationIdentity] = &[];
    let agrees = snapshot_export_conversations_match(empty, no_requests);
    assert(agrees);
}


pub fn check_snapshot_export_conversation_literals(
    item: HomeSnapshotExportConversation, other: HomeSnapshotConversationIdentity,
)
    requires ((item.identity.agent_id@ != other.agent_id@)
        || (item.identity.conversation_id@ != other.conversation_id@)),
{
    let observed = [item];
    let different = [other];
    let unmatched = snapshot_export_conversations_match(observed.as_slice(), different.as_slice());
    let no_requests: &[HomeSnapshotConversationIdentity] = &[];
    let wrong_length = snapshot_export_conversations_match(observed.as_slice(), no_requests);
    assert(!unmatched && !wrong_length);
}

}
