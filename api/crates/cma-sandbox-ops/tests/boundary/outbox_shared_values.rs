use cma_sandbox_ops::outbox_shared_values::*;
use cma_types::{
    sandbox_shard_id, AgentId, CompensationDebtKind, DeterministicKeyTree, SandboxId, SubjectId,
    WorkspaceId,
};

#[test]
fn outbox_settlement_closes_only_when_both_lists_are_empty() {
    for (missing, unresolved, closed) in [
        (vec![], vec![], true),
        (vec!["missing".to_owned()], vec![], false),
        (vec![], vec!["unresolved".to_owned()], false),
        (
            vec!["missing".to_owned()],
            vec!["unresolved".to_owned()],
            false,
        ),
    ] {
        assert_eq!(
            outbox_settlement_closed(&SettlementGate {
                missing,
                unresolved
            }),
            closed
        );
    }
}

#[test]
fn outbox_shared_values_preserve_builders() {
    let receipt = cma_sandbox_domain::retirement_seal::RetirementReceipt {
        sandbox_id: SandboxId("sandbox".into()),
        owner: SubjectId("owner".into()),
        op_id: "retirement".into(),
        op_fence: 7,
        accepted_at_ms: 3,
    };
    assert_eq!(
        retirement_home_release_key(&receipt),
        DeterministicKeyTree::new("sandbox", "retirement", 7)
            .compensation_debt_key(CompensationDebtKind::HomeStorageRelease),
    );
    for (resource, id, tag) in [
        (
            DebtResource::Sandbox(SandboxId("sandbox".into())),
            "sandbox",
            "sandbox",
        ),
        (
            DebtResource::Workspace(WorkspaceId("work".into())),
            "work",
            "workspace",
        ),
        (
            DebtResource::Agent(AgentId("agent-a".into())),
            "agent-a",
            "agent",
        ),
    ] {
        assert_eq!(debt_resource_text(&resource), (id, tag));
        let origin = Origin {
            resource,
            sandbox_id: SandboxId("sandbox".into()),
            owner_id: SubjectId("owner".into()),
            op_id: "provision".into(),
            op_fence: 7,
            write_fence: 13,
        };
        let expected = DeterministicKeyTree::new(id, "provision", 7);
        assert_eq!(outbox_origin_shard(&origin), sandbox_shard_id("sandbox"));
        assert_eq!(
            outbox_origin_key_tree(&origin).credential_issuance_key(),
            expected.credential_issuance_key()
        );
        let kind = CompensationDebtKind::CredentialRevoke;
        assert_eq!(
            outbox_origin_debt_key(&origin, kind),
            expected.compensation_debt_key(kind)
        );
    }
    let gate = SettlementGate {
        missing: Vec::new(),
        unresolved: Vec::new(),
    };
    assert!(outbox_settlement_closed(&gate));
    let missing = SettlementGate {
        missing: vec!["missing".to_owned()],
        ..gate.clone()
    };
    assert!(!outbox_settlement_closed(&missing));
    let unresolved = SettlementGate {
        unresolved: vec!["unresolved".to_owned()],
        ..gate
    };
    assert!(!outbox_settlement_closed(&unresolved));
}
