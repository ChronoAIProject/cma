use cma_core_store::delete_publication::terminal::{
    delete_terminal_frame, DeleteTerminalFrame, DeleteTerminalWrite,
};
use cma_core_store::delete_publication::{
    delete_predecessor_matches, delete_purge_matches, PurgeAuthority, PurgeCheckout,
    PurgeProvenance, PurgeReceipt, PurgeRequest,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn terminal_frame_binds_the_exact_successor_and_receipt() {
    let at = "2027-01-02T06:00:00Z";
    let key = "numbered-delete";
    let finality = ("purge receipt", 11);
    let frame = DeleteTerminalFrame {
        status: AgentStatus::Deleted,
        revision: 8,
        sequence: 10,
        settled_at: at,
        agent_fence: 11,
        write_fence: 11,
        operation_id: key,
        finality,
    };
    assert_eq!(
        delete_terminal_frame(7, 9, at, 8, 11, key, finality),
        DeleteTerminalWrite::Publish(frame)
    );
    assert!(matches!(
        delete_terminal_frame(7, 9, at, 11, 8, key, finality),
        DeleteTerminalWrite::Publish(DeleteTerminalFrame {
            agent_fence: 11,
            write_fence: 8,
            ..
        }),
    ));
    assert_eq!(
        delete_terminal_frame(u64::MAX, u64::MAX, at, 8, 11, key, finality),
        DeleteTerminalWrite::RevisionExhausted,
    );
    assert_eq!(
        delete_terminal_frame(7, u64::MAX, at, 8, 11, key, finality),
        DeleteTerminalWrite::SequenceExhausted,
    );
}

#[test]
fn delete_predecessor_requires_the_current_unencumbered_worktree_slot() {
    for (revision, status, turn, stop, bound, expected) in [
        (12, "deleting", false, false, Some("agent-a"), true),
        (11, "deleting", false, false, Some("agent-a"), false),
        (12, "deleted", false, false, Some("agent-a"), false),
        (12, "deleting", true, false, Some("agent-a"), false),
        (12, "deleting", false, true, Some("agent-a"), false),
        (12, "deleting", false, false, None, false),
        (12, "deleting", false, false, Some("agent-b"), false),
    ] {
        assert_eq!(
            delete_predecessor_matches(revision, 12, status, turn, stop, "agent-a", bound),
            expected
        );
    }
}

#[test]
fn delete_purge_binds_the_original_operation_and_current_writer() {
    let checkout = PurgeCheckout {
        workspace: "project",
        worktree: "branch",
    };
    let authority = PurgeAuthority {
        sandbox_status: "active",
        sandbox: "sandbox-a",
        generation: Some(11),
        boot: Some("boot-a"),
        home: Some("home-a"),
        workspace: "workspace-a",
        checkout,
        agent: "agent-a",
        origin_fence: 5,
        write_fence: 9,
        operation: "purge-a",
    };
    let provenance = PurgeProvenance {
        origin_fence: 5,
        workspace: Some("workspace-a"),
        sandbox: "sandbox-a",
        generation: 11,
        boot: "boot-a",
        home: "home-a",
    };
    let request = PurgeRequest {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
        checkout: Some(checkout),
        provenance: Some(provenance),
    };
    let receipt = PurgeReceipt {
        fence: 9,
        operation: "purge-a",
        slot: "agent-a",
    };
    assert!(delete_purge_matches(authority, request, receipt));
    assert!(delete_purge_matches(
        PurgeAuthority {
            origin_fence: 9,
            ..authority
        },
        PurgeRequest {
            provenance: Some(PurgeProvenance {
                origin_fence: 9,
                ..provenance
            }),
            ..request
        },
        receipt,
    ));

    for stale_authority in [
        PurgeAuthority {
            sandbox_status: "paused",
            ..authority
        },
        PurgeAuthority {
            generation: None,
            ..authority
        },
        PurgeAuthority {
            boot: None,
            ..authority
        },
        PurgeAuthority {
            home: None,
            ..authority
        },
    ] {
        assert!(!delete_purge_matches(stale_authority, request, receipt));
    }
    for different_request in [
        PurgeRequest {
            provenance: None,
            ..request
        },
        PurgeRequest {
            checkout: None,
            ..request
        },
        PurgeRequest {
            checkout: Some(PurgeCheckout {
                workspace: "other",
                ..checkout
            }),
            ..request
        },
        PurgeRequest {
            checkout: Some(PurgeCheckout {
                worktree: "other",
                ..checkout
            }),
            ..request
        },
        PurgeRequest {
            fence: 5,
            ..request
        },
        PurgeRequest {
            slot: "agent-b",
            ..request
        },
        PurgeRequest {
            operation: "purge-b",
            ..request
        },
    ] {
        assert!(!delete_purge_matches(authority, different_request, receipt));
    }
    for different_provenance in [
        PurgeProvenance {
            origin_fence: 9,
            ..provenance
        },
        PurgeProvenance {
            workspace: None,
            ..provenance
        },
        PurgeProvenance {
            workspace: Some("workspace-b"),
            ..provenance
        },
        PurgeProvenance {
            sandbox: "sandbox-b",
            ..provenance
        },
        PurgeProvenance {
            generation: 12,
            ..provenance
        },
        PurgeProvenance {
            boot: "boot-b",
            ..provenance
        },
        PurgeProvenance {
            home: "home-b",
            ..provenance
        },
    ] {
        let different_request = PurgeRequest {
            provenance: Some(different_provenance),
            ..request
        };
        assert!(!delete_purge_matches(authority, different_request, receipt));
    }
    for different_receipt in [
        PurgeReceipt {
            fence: 5,
            ..receipt
        },
        PurgeReceipt {
            slot: "agent-b",
            ..receipt
        },
        PurgeReceipt {
            operation: "purge-b",
            ..receipt
        },
    ] {
        assert!(!delete_purge_matches(authority, request, different_receipt));
    }
}
