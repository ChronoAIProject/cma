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
}
