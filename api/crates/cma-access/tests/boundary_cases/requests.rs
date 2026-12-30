use cma_access::requests::AgentAccessPhase;
use cma_sandbox_domain::agent_access::AgentAccessStatus;

#[test]
fn access_request_phases_keep_their_stored_tags_and_public_status() {
    use AgentAccessPhase as P;
    use AgentAccessStatus as S;
    for (phase, tag, status, wire, terminal, applying) in [
        (P::Pending, "pending", S::Pending, "pending", false, false),
        (
            P::Connecting,
            "connecting",
            S::Connecting,
            "connecting",
            false,
            false,
        ),
        (
            P::WaitingQuiet,
            "waiting_quiet",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Updating,
            "updating",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (P::Pausing, "pausing", S::Applying, "applying", false, true),
        (
            P::Granting,
            "granting",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Reviving,
            "reviving",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Notifying,
            "notifying",
            S::Applying,
            "applying",
            false,
            true,
        ),
        (
            P::Succeeded,
            "succeeded",
            S::Succeeded,
            "succeeded",
            true,
            false,
        ),
        (P::Denied, "denied", S::Denied, "denied", true, false),
        (P::Failed, "failed", S::Failed, "failed", true, false),
    ] {
        assert_eq!(serde_json::to_value(phase).unwrap(), tag);
        assert_eq!(
            serde_json::from_value::<P>(serde_json::json!(tag)).unwrap(),
            phase
        );
        assert_eq!(phase.status(), status);
        assert_eq!(serde_json::to_value(phase.status()).unwrap(), wire);
        assert_eq!(phase.terminal(), terminal);
        assert_eq!(phase.applying(), applying);
    }
    assert!(serde_json::from_value::<P>(serde_json::json!("applying")).is_err());
    assert!(serde_json::from_value::<S>(serde_json::json!("waiting_quiet")).is_err());
}
