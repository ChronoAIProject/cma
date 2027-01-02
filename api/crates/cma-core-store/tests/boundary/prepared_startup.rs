use cma_core_store::create_rollback::prepared_startup::unpublished_prepared_startup;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::AgentStatus,
};

#[test]
fn only_the_original_unopened_start_can_publish_ready() {
    let original = || LeaseObservation {
        id: "admitted",
        kind: MajorOpKind::StartAgent,
        fence: 1,
        owner: "holder",
        until_ms: 500,
        deadline_ms: 1_000,
        phase: OpExecPhase::Executing,
        origin: 1,
    };
    let starting = AgentStatus::Starting;
    let stop = 1u64;
    let allowed = unpublished_prepared_startup::<u64>;
    assert!(allowed("admitted", &original(), starting, None, None, None));
    for (status, requested_stop, conversation, generation) in [
        (AgentStatus::Ready, None, None, None),
        (starting, Some(&stop), None, None),
        (starting, None, Some("opened"), None),
        (starting, None, None, Some(1)),
    ] {
        assert!(!allowed(
            "admitted",
            &original(),
            status,
            requested_stop,
            conversation,
            generation
        ));
    }
    for foreign in [
        LeaseObservation {
            id: "other",
            ..original()
        },
        LeaseObservation {
            kind: MajorOpKind::ClaimPreparedSandbox,
            ..original()
        },
        LeaseObservation {
            fence: 2,
            ..original()
        },
        LeaseObservation {
            origin: 2,
            ..original()
        },
        LeaseObservation {
            phase: OpExecPhase::FencingRollback,
            ..original()
        },
    ] {
        assert!(!allowed("admitted", &foreign, starting, None, None, None));
    }
}
