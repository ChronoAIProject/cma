use cma_core_store::sandbox_storage::retirement_seal_plan::*;
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn retirement_seal_preserves_original_event_order_and_write_route() {
    assert!(matches!(
        retirement_deferred_agents(Some("exact-batch")),
        RetirementDeferredAgents::Complete("exact-batch")
    ));
    assert!(matches!(
        retirement_deferred_agents(None::<u64>),
        RetirementDeferredAgents::None
    ));
    let agents = ["preclosed-agent", "deferred-agent"];
    let workspaces = ["first-workspace", "second-workspace"];
    let plan = retirement_seal_events(&agents, &workspaces, SandboxStatus::Paused).unwrap();
    assert_eq!(plan.child_count, 4);
    assert!(matches!(
        plan.events.as_slice(),
        [
            RetirementSealEvent::AgentDeleted(&"preclosed-agent"),
            RetirementSealEvent::AgentDeleted(&"deferred-agent"),
            RetirementSealEvent::WorkspaceRemoved(&"first-workspace"),
            RetirementSealEvent::WorkspaceRemoved(&"second-workspace"),
            RetirementSealEvent::Started(SandboxStatus::Paused),
        ]
    ));
    let existing = retirement_seal_events(&agents, &workspaces, SandboxStatus::Retiring).unwrap();
    assert_eq!(existing.child_count, 4);
    assert_eq!(existing.events.len(), 4);
    let empty =
        retirement_seal_events(&[] as &[u64], &[] as &[u64], SandboxStatus::Retiring).unwrap();
    assert!(empty.events.is_empty());
    assert!(matches!(
        retirement_seal_write(Some("original-parent"), Some("same-claim")),
        RetirementSealWrite::Merged {
            parent: "original-parent",
            folded_claim: Some("same-claim")
        }
    ));
    assert!(matches!(
        retirement_seal_write(None::<&str>, Some("same-claim")),
        RetirementSealWrite::Unmerged {
            folded_claim: Some("same-claim")
        }
    ));
    assert!(matches!(
        retirement_seal_write(Some("original-parent"), None::<&str>),
        RetirementSealWrite::Merged {
            parent: "original-parent",
            folded_claim: None
        }
    ));
}
