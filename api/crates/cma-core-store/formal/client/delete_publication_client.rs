use cma_core_store::delete_publication::terminal::{
    delete_terminal_frame, delete_terminal_guard, DeleteFinalitySource, DeleteTerminalTarget,
    DeleteTerminalWrite,
};
use cma_core_store::delete_publication::*;
use vstd::prelude::*;

verus! {
    fn predecessor(
        revision: u64,
        expected: u64,
        status: &str,
        has_turn: bool,
        has_stop: bool,
        agent: &str,
        bound: Option<&str>,
    ) {
        if delete_predecessor_matches(revision, expected, status, has_turn, has_stop, agent, bound) {
            assert(revision == expected);
            assert(status@ == "deleting"@);
            assert(bound matches Some(slot) && slot@ == agent@);
        }

        let current = delete_predecessor_matches(12, 12, "deleting", false, false, "a", Some("a"));
        assert(current);
        let stopped = delete_predecessor_matches(12, 12, "deleting", false, true, "a", Some("a"));
        assert(!stopped); // checks delete_predecessor_result with delete_publication_client::predecessor in delete_publication::delete_predecessor_requires_the_current_unencumbered_worktree_slot
    }

    fn purge(authority: PurgeAuthority, request: PurgeRequest, receipt: PurgeReceipt) {
        if delete_purge_matches(authority, request, receipt) {
            assert(request.fence == authority.write_fence);
            assert(receipt.slot@ == authority.agent@);
            assert(receipt.operation@ == authority.operation@);
            assert(request.provenance matches Some(provenance)
                && provenance.origin_fence == authority.origin_fence);
        }

        let checkout = PurgeCheckout { workspace: "project", worktree: "work" };
        let snapshot = PurgeAuthority {
            sandbox_status: "active", sandbox: "sandbox-a", generation: Some(11),
            boot: Some("boot-a"), home: Some("home-a"), workspace: "workspace-a", checkout,
            agent: "agent-a", origin_fence: 5, write_fence: 9, operation: "purge-a",
        };
        let issued = PurgeRequest {
            fence: 9, operation: "purge-a", slot: "agent-a", checkout: Some(checkout),
            provenance: Some(PurgeProvenance {
                origin_fence: 5, workspace: Some("workspace-a"), sandbox: "sandbox-a",
                generation: 11, boot: "boot-a", home: "home-a",
            }),
        };
        let current = delete_purge_matches(snapshot, issued, PurgeReceipt { fence: 9, operation: "purge-a", slot: "agent-a" });
        assert(current);
        let previous = delete_purge_matches(snapshot, issued, PurgeReceipt { fence: 5, operation: "purge-a", slot: "agent-a" });
        assert(!previous); // checks delete_purge_result with delete_publication_client::purge in delete_publication::delete_purge_binds_the_original_operation_and_current_writer
    }

    fn terminal_frame() {
        let frame = delete_terminal_frame(7, 9, "settlement time", 8, 5, "delete operation", 31u8);
        let revision_overflow = delete_terminal_frame(u64::MAX, u64::MAX, "time", 8, 5, "delete", 31u8);
        let sequence_overflow = delete_terminal_frame(7, u64::MAX, "time", 8, 5, "delete", 31u8);
        assert(revision_overflow is RevisionExhausted && sequence_overflow is SequenceExhausted && (frame matches DeleteTerminalWrite::Publish(frame) && frame.status is Deleted && frame.revision == 8 && frame.sequence == 10 && frame.settled_at@ == "settlement time"@ && frame.agent_fence == 8 && frame.write_fence == 5 && frame.operation_id@ == "delete operation"@ && frame.finality == 31)); // checks delete_terminal_frame_result with delete_publication_client::terminal_frame in delete_publication::terminal_frame_binds_the_exact_successor_and_receipt
    }

    fn terminal_guard(target: DeleteTerminalTarget, lease: &u64, fence: u64) {
        let purged = delete_terminal_guard(DeleteFinalitySource::Purged, target, lease, fence);
        let undispatched = delete_terminal_guard(DeleteFinalitySource::Undispatched, target, lease, fence);
        let offline = delete_terminal_guard(DeleteFinalitySource::Offline, target, lease, fence);
        assert(purged.status is Deleting && purged.target == target && purged.lease == lease && purged.write_fence == fence && purged.require_live_custody && undispatched.require_live_custody && !offline.require_live_custody); // checks delete_terminal_guard_result with delete_publication_client::terminal_guard in delete_publication::terminal_guard_binds_the_row_and_requires_live_custody_only_for_numbered_delete
    }
}
