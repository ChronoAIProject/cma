use cma_runtime::conflict_capture::*;
use cma_runtime::mutation_receipt::FenceView;

#[test]
fn conflict_capture_boundaries() {
    assert_eq!(capture_scope(Scope::Slot("a","s"),"a","s"),Capture::Slot);
    assert_eq!(capture_scope(Scope::Slot("a","s"),"a","t"),Capture::Refuse);
    assert!(evidence_writable(1));
    assert!(!evidence_writable(4));
    assert!(refusal_permit("open_agent_complete","a","a"));
    assert!(!refusal_permit("open_agent_complete","a","b"));
    assert!(opening_receipt("open_agent_complete",3));
    assert!(!opening_receipt("open_agent_complete",2));
    assert_eq!(observation_fence(5,4),5);
    assert_eq!(observation_fence(3,4),4);
    assert_eq!(observed_workspace(Some((2,1))),1);
    assert_eq!(observed_workspace(Some((2,0))),2);
    assert!(evidence_store("s","s"));
    assert!(!evidence_store("s","x"));
    assert!(sandbox_advanced(1,2));
    assert!(!sandbox_advanced(2,2));
    assert!(last_admission(3,3));
    assert!(!last_admission(2,3));
    assert!(completion_witness(&[4,7,2],7));
    assert!(!completion_witness(&[4,8,7],7));
    assert!(workspace_lineage((3,5,1,2,Some(4)),(3,1,2,4),FenceLimit::AgentSlot(5)));
    assert!(!workspace_lineage((3,5,1,2,Some(6)),(3,1,2,4),FenceLimit::AgentSlot(5)));
    assert!(purge_ceiling(5,FenceLimit::AgentSlot(5)));
    assert!(!purge_ceiling(5,FenceLimit::Workspace(5)));
    let sample = FenceView { store_id: "d", generation: 1, workspace_id: "w", slot_id: "s", operation: "a", fenced_at: 2, originating_fence: 2, sandbox_barrier: 0, workspace_barrier: 0, admission_rank: 1 };
    assert!(refusal_limits(sample));
    assert!(!refusal_limits(FenceView { admission_rank: 0, ..sample }));
    assert!(coordinate_lengths(b"w",b"s"));
    assert!(!coordinate_lengths(b"w",b""));
    assert!(operation_digest(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    assert!(!operation_digest(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaA"));
    assert!(!completion_witness(&[], 0));
    assert_eq!(observation_fence(u64::MAX,0),u64::MAX);
}
