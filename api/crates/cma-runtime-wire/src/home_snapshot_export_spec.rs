pub use receipt_checks::{snapshot_archive_size_rule, snapshot_export_header_rule};
pub use receipt_checks::{snapshot_archive_reference_matches, snapshot_archive_reference_rule};

verus! {

pub open spec fn snapshot_export_conversation_at(
    observed: HomeSnapshotExportConversation, expected: HomeSnapshotConversationIdentity,
) -> bool {
    &&& observed.identity.agent_id@ == expected.agent_id@
    &&& observed.identity.conversation_id@ == expected.conversation_id@
    &&& crate::runtime_ledger_maintenance::ledger_hex_sha256_rule(
        vstd::utf8::encode_utf8(observed.archive_sha256@),
    )
}

pub open spec fn snapshot_export_conversations_rule(
    observed: Seq<HomeSnapshotExportConversation>,
    expected: Seq<HomeSnapshotConversationIdentity>,
    accepted: bool,
) -> bool {
    accepted == (observed.len() == expected.len()
        && forall |i: int| 0 <= i < observed.len() ==>
            snapshot_export_conversation_at(#[trigger] observed[i], expected[i]))
}

}
