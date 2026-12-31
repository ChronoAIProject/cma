use cma_core_store::agent_capacity_recovery::restart_route::{
    recovery_restart_route, RestartRoute,
};
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn restart_route_retains_evidence_precedence_and_revision() {
    use AgentStatus::{Failed, Ready, WaitingApproval, Working};
    use RestartRoute::{Deferred, InvalidEvidence, Ordinary, ReadRetained};

    assert_eq!(
        recovery_restart_route(false, false, false, Failed, true, 17),
        Ordinary(17)
    );
    for status in [Ready, Working, WaitingApproval] {
        assert_eq!(
            recovery_restart_route(true, false, false, status, false, u64::MAX),
            Ordinary(u64::MAX)
        );
        assert_eq!(
            recovery_restart_route(true, false, false, status, true, 19),
            Deferred
        );
    }
    assert_eq!(
        recovery_restart_route(true, false, false, Failed, false, 19),
        Deferred
    );
    assert_eq!(
        recovery_restart_route(true, false, true, Working, false, 20),
        Deferred
    );
    assert_eq!(
        recovery_restart_route(false, true, false, Ready, false, 21),
        InvalidEvidence
    );
    assert_eq!(
        recovery_restart_route(false, false, true, Ready, false, 21),
        InvalidEvidence
    );
    for publication in [false, true] {
        assert_eq!(
            recovery_restart_route(true, true, publication, Failed, true, 22),
            ReadRetained
        );
    }
}
