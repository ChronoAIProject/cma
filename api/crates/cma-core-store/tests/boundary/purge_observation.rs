use cma_core_store::delete_publication::purge_observation::{
    purge_home_source, purge_observed_receipt,
};
use cma_core_store::delete_publication::{
    PurgeAuthority, PurgeCheckout, PurgeProvenance, PurgeReceipt, PurgeRequest,
};

#[test]
fn requires_provenance_and_binding_before_reading_home() {
    assert_eq!(purge_home_source(Some(3), Some(5), Some(&7)), Some(&7));
    assert_eq!(
        purge_home_source::<u8, u8, u8>(Some(3), None, Some(&7)),
        None
    );
    assert_eq!(
        purge_home_source::<u8, u8, u8>(None, Some(5), Some(&7)),
        None
    );
    assert_eq!(
        purge_home_source::<u8, u8, u8>(Some(3), Some(5), None),
        None
    );
}

#[test]
fn only_the_observed_home_authorizes_both_purge_paths() {
    let checkout = PurgeCheckout {
        workspace: "project",
        worktree: "tree",
    };
    let authority = PurgeAuthority {
        sandbox_status: "active",
        sandbox: "sandbox-a",
        generation: Some(11),
        boot: Some("boot-a"),
        home: Some("home-b"),
        workspace: "workspace-a",
        checkout,
        agent: "agent-a",
        origin_fence: 5,
        write_fence: 9,
        operation: "purge-a",
    };
    let request = PurgeRequest {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
        checkout: Some(checkout),
        provenance: Some(PurgeProvenance {
            origin_fence: 5,
            workspace: Some("workspace-a"),
            sandbox: "sandbox-a",
            generation: 11,
            boot: "boot-a",
            home: "home-a",
        }),
    };
    let receipt = PurgeReceipt {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
    };
    for claimed in [false, true] {
        assert!(purge_observed_receipt::<()>(
            authority,
            Some(Ok("home-a")),
            request,
            receipt,
            claimed
        ));
        assert!(!purge_observed_receipt::<()>(
            authority,
            Some(Ok("home-b")),
            request,
            receipt,
            claimed
        ));
        assert!(!purge_observed_receipt::<()>(
            authority, None, request, receipt, claimed
        ));
        assert!(!purge_observed_receipt(
            authority,
            Some(Err(())),
            request,
            receipt,
            claimed
        ));
    }
}
