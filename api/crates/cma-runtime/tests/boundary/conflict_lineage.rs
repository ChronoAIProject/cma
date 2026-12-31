use cma_runtime::conflict_lineage::*;
use cma_runtime::mutation_receipt::FenceView;

#[test]
fn conflict_lineage_boundaries() {
    assert_eq!(history_window(i64::MIN, 0, 4), Window::Invalid);
    assert_eq!(history_window(10, 9, 4), Window::Refuse);
    assert_eq!(history_window(10, 10, 4), Window::Empty);
    assert_eq!(history_window(10, 14, 4), Window::Read(4));
    assert_eq!(history_window(10, 15, 4), Window::Refuse);
    assert!(history_length(4, 4));
    assert!(!history_length(3, 4));
    assert_eq!(admission_at(7, 2, 10), Some(true));
    assert_eq!(admission_at(7, 2, 11), Some(false));
    assert_eq!(admission_at(i64::MAX, 0, 0), None);
    assert!(purge_identity("id", "id", "slot", "slot"));
    assert!(!purge_identity("id", "id", "slot", "other"));
    assert_eq!(closing_barrier(2, 1), Some(1));
    assert_eq!(closing_barrier(0, 1), None);
    assert_eq!(closing_barrier(2, 2), None);
    assert!(active_purge("p", "p", 6, 6));
    assert!(!active_purge("p", "p", 5, 6));
    assert!(purge_lineage(1, 1, 2, 3, 3, 4));
    assert!(!purge_lineage(1, 1, 2, 3, 3, 3));
    assert!(permit_coordinates("w", "s", "w", "s"));
    assert!(!permit_coordinates("w", "s", "W", "s"));
    assert_eq!(removal_action(4, None), Removal::Retain);
    assert_eq!(removal_action(4, Some((4, 0))), Removal::Retain);
    assert_eq!(removal_action(4, Some((5, 1))), Removal::QueryPending);
    assert_eq!(removal_action(4, Some((5, 0))), Removal::Superseded);
    assert_eq!(removal_action(4, Some((6, 1))), Removal::Superseded);
    let row = Admission {
        operation: "p",
        action: "purge_agent_slot",
        sandbox_barrier: 1,
        workspace_barrier: 2,
        generation: &[0; 8],
        boot_id: None,
        state: 1,
        terminal_rank: None,
        outcome: None,
    };
    assert_eq!(later_evidence(row, (1, 2), Some("p")), Evidence::Pending);
    assert_eq!(later_evidence(row, (2, 2), Some("p")), Evidence::Reject);
    let completed = Admission {
        state: 2,
        terminal_rank: Some(1),
        outcome: Some(b"{}"),
        ..row
    };
    assert_eq!(
        later_evidence(completed, (1, 2), Some("p")),
        Evidence::Reject
    );
    assert_eq!(
        later_evidence(completed, (1, 2), None),
        Evidence::DecodePurge
    );
    let refusal = Admission {
        state: 3,
        action: "open_agent_complete",
        ..completed
    };
    assert_eq!(
        later_evidence(refusal, (1, 2), None),
        Evidence::DecodeRefusal
    );
    assert!(retained_loser("open_agent_complete", 3, 1, 2, (1, 2)));
    assert!(!retained_loser("open_agent_complete", 2, 1, 2, (1, 2)));
    assert!(cleanup_origin("a", "a", 1, 2, 1, 1));
    assert!(!cleanup_origin("a", "a", 3, 2, 1, 1));
    assert_eq!(boot_lineage(&[0; 8], None, 1), Some(true));
    assert_eq!(boot_lineage(&1u64.to_be_bytes(), None, 1), Some(false));
    assert_eq!(boot_lineage(&[0; 8], Some("b"), 1), Some(false));
    assert_eq!(boot_lineage(&1u64.to_be_bytes(), Some("b"), 1), Some(true));
    assert_eq!(boot_lineage(&[], None, 1), Some(false));
    assert_eq!(boot_lineage(&[], Some("b"), 1), None);
    assert!(matching_barriers(1, 2, (1, 2)));
    assert!(!matching_barriers(1, 2, (2, 1)));

    let claim = FenceView {
        store_id: "s",
        workspace_id: "w",
        slot_id: "a",
        generation: 1,
        operation: "o",
        originating_fence: 2,
        fenced_at: 3,
        sandbox_barrier: 4,
        workspace_barrier: 5,
        admission_rank: 6,
    };
    let scope = ("s", "w", "a");
    let exact = refusal_matches(claim, scope, ("o", 2, 4, 5, 6), (1, 3));
    let other = refusal_matches(claim, scope, ("o", 2, 4, 5, 7), (1, 3));
    assert!(exact);
    assert!(!other);
}
