#[test]
fn inspection_parking_binds_the_exact_owner_and_runtime() {
    use cma_sandbox_ops::agent_worker::inspection_park_rules::*;

    let owner = || InspectionOwner {
        agent: "agent",
        member: "holder",
        epoch: 5,
        protocol: 2,
    };
    assert!(matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        InspectionOwner {
            epoch: 4,
            ..owner()
        },
        owner(),
        "runtime",
        Some("runtime"),
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "foreign",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        None
    ));
    assert!(!permits_start_inspection_park(true, true));
    assert!(permits_start_inspection_park(true, false));
    assert!(permits_start_inspection_park(false, true));
}

#[tokio::test]
async fn numbered_park_requires_exact_owner_runtime_and_failure() {
    use cma_sandbox_ops::agent_worker::{
        inspection_park::{inspection_failure_class, park_numbered_inspection},
        inspection_park_rules::{inspection_start_route, InspectionOwner, InspectionRefusalClass},
    };
    use layer2_core::{
        agent_ownership::OwnershipToken,
        sandbox::{lifecycle::MajorOpKind, store::InMemorySandboxStore},
        AgentId,
    };
    use layer3_adapter::owner_protocol::OwnershipFailureReason::{self, *};
    use std::sync::OnceLock;

    let token = OwnershipToken {
        agent_id: AgentId("agent".into()),
        instance_id: "member".into(),
        epoch: 4,
        protocol: 3,
    };
    let empty = OnceLock::new();
    let store = InMemorySandboxStore::default();
    assert!(!park_numbered_inspection(&store, &token, &empty)
        .await
        .unwrap());

    fn owner(epoch: u64) -> InspectionOwner<'static> {
        InspectionOwner {
            agent: "agent",
            member: "member",
            epoch,
            protocol: 3,
        }
    }
    let cases: [(OwnershipFailureReason, bool); 10] = [
        (MissingRoute, true),
        (ProtocolMismatch, true),
        (LeaseMismatch, true),
        (HttpAuthRefused, true),
        (HttpRefused, true),
        (MalformedReply, true),
        (LocalCapacityRefused, true),
        (TransportUnavailable, false),
        (Deadline, false),
        (AuthorityLost, true),
    ];
    for (reason, start_allowed) in cases {
        let class = inspection_failure_class(reason);
        assert_eq!(
            matches!(class, InspectionRefusalClass::Other),
            start_allowed
        );
        assert_eq!(
            inspection_start_route(
                owner(4),
                owner(4),
                "original",
                Some("original"),
                MajorOpKind::StartAgent,
                class
            ),
            start_allowed
        );
        assert!(inspection_start_route(
            owner(4),
            owner(4),
            "original",
            Some("original"),
            MajorOpKind::RestartAgent,
            class
        ));
        assert!(!inspection_start_route(
            owner(3),
            owner(4),
            "original",
            Some("original"),
            MajorOpKind::RestartAgent,
            class
        ));
        assert!(!inspection_start_route(
            owner(4),
            owner(4),
            "original",
            Some("other"),
            MajorOpKind::RestartAgent,
            class
        ));
        assert!(!inspection_start_route(
            owner(4),
            owner(4),
            "original",
            None,
            MajorOpKind::RestartAgent,
            class
        ));
    }
}
