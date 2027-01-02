use cma_core_store::delete_publication::offline_path::offline_delete_slot;
use cma_core_store::delete_publication::offline_path::{offline_delete_paths, OfflineDeletePaths};
use cma_sandbox_domain::status::WorktreeStatus;

#[test]
fn offline_delete_rejects_non_component_slots() {
    for slot in ["", ".", "..", "/", "/agt-a", "agt/a", "agt-a/"] {
        assert!(!offline_delete_slot(slot.as_bytes()), "{slot:?}");
    }
    for slot in ["agt-a", "...", "agt.é", "agt-／"] {
        assert!(offline_delete_slot(slot.as_bytes()), "{slot:?}");
    }
}

#[test]
fn offline_companions_preserve_original_checkout_and_refusal_order() {
    use OfflineDeletePaths::*;
    use WorktreeStatus::{Creating, Ready, Removed};

    let key = [b'a'; 64];
    let retained = Some((key.as_slice(), "original-key"));
    let invalid = Some((b"malformed".as_slice(), "malformed-key"));
    let path = "/home/workspace/.worktrees/wt-1";
    assert_eq!(
        offline_delete_paths(b"/", Removed, retained, path, path),
        InvalidAgentSlot
    );
    assert_eq!(
        offline_delete_paths(b"agt-a", Removed, invalid, path, "another-path"),
        CheckRemovedCheckout(Some("malformed-key"))
    );
    assert_eq!(
        offline_delete_paths::<&str>(b"agt-a", Removed, None, path, path),
        CheckRemovedCheckout(None)
    );
    assert_eq!(
        offline_delete_paths(b"agt-a", Ready, invalid, path, path),
        InvalidWorktreeIdentity
    );
    assert_eq!(
        offline_delete_paths::<&str>(b"agt-a", Ready, None, path, path),
        MissingReadyWorktree
    );
    assert_eq!(
        offline_delete_paths::<&str>(b"agt-a", Creating, None, path, path),
        AgentHome
    );
    assert_eq!(
        offline_delete_paths(b"agt-a", Ready, retained, path, "another-path"),
        InvalidWorktreeIdentity
    );
    assert_eq!(
        offline_delete_paths(b"agt-a", Ready, retained, path, path),
        AgentHomeAndWorktree {
            key: "original-key",
            path
        }
    );
}
