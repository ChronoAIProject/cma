use cma_core_store::delete_publication::{PurgeAuthority, PurgeCheckout, PurgeProvenance, PurgeReceipt, PurgeRequest};
use cma_core_store::delete_publication::purge_observation::{purge_home_source, purge_observed_receipt};
use vstd::prelude::*;

verus! {

fn home_is_read_only_with_both_witnesses() {
    let home = 7u8;
    let readable = purge_home_source(Some(3u8), Some(5u8), Some(&home));
    let no_home = purge_home_source::<u8, u8, u8>(Some(3), Some(5), None);
    let no_binding = purge_home_source::<u8, u8, u8>(Some(3), None, Some(&home));
    let no_provenance = purge_home_source::<u8, u8, u8>(None, Some(5), Some(&home));
    assert(readable == Some(&home) && no_home is None && no_binding is None && no_provenance is None); // checks purge_home_source_result with purge_observation_client::home_is_read_only_with_both_witnesses in purge_observation::requires_provenance_and_binding_before_reading_home
}

fn observed_home_is_required_on_both_paths() {
    proof { reveal_strlit("home-a"); reveal_strlit("home-b"); }
    let checkout = PurgeCheckout { workspace: "project", worktree: "tree" };
    let authority = PurgeAuthority {
        sandbox_status: "active", sandbox: "sandbox-a", generation: Some(11),
        boot: Some("boot-a"), home: Some("home-b"), workspace: "workspace-a", checkout,
        agent: "agent-a", origin_fence: 5, write_fence: 9, operation: "purge-a",
    };
    let request = PurgeRequest {
        fence: 9, operation: "purge-a", slot: "agent-a", checkout: Some(checkout),
        provenance: Some(PurgeProvenance {
            origin_fence: 5, workspace: Some("workspace-a"), sandbox: "sandbox-a",
            generation: 11, boot: "boot-a", home: "home-a",
        }),
    };
    let receipt = PurgeReceipt { fence: 9, operation: "purge-a", slot: "agent-a" };
    let claimed = purge_observed_receipt::<u8>(authority, Some(Ok("home-a")), request, receipt, true);
    let legacy = purge_observed_receipt::<u8>(authority, Some(Ok("home-a")), request, receipt, false);
    let absent = purge_observed_receipt::<u8>(authority, None, request, receipt, true);
    let malformed = purge_observed_receipt(authority, Some(Err(7u8)), request, receipt, false);
    let foreign = purge_observed_receipt::<u8>(authority, Some(Ok("home-b")), request, receipt, true);
    assert(claimed && legacy && !absent && !malformed && !foreign); // checks purge_observed_receipt_result with purge_observation_client::observed_home_is_required_on_both_paths in purge_observation::only_the_observed_home_authorizes_both_purge_paths
}

}
