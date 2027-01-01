use cma_sandbox_adapter::hosted_context_goal_policy::{context_goal_safe, context_goal_update, context_goal_update_kind, ContextGoalState};

#[test]
fn context_goal_obeys_exact_session_and_sticky_safety() {
    let safe = || ContextGoalState {
        session: Some("s"),
        safe: true,
    };
    assert!(context_goal_update_kind(Some("session_info_update")));
    assert!(!context_goal_update_kind(Some("SESSION_INFO_UPDATE")));
    assert!(!context_goal_update_kind(Some("usage_update")));
    assert!(!context_goal_update_kind(None));
    assert!(context_goal_safe(safe(), "s"));
    assert!(!context_goal_safe(safe(), "S"));
    assert!(!context_goal_safe(
        ContextGoalState {
            session: None,
            safe: true
        },
        "s"
    ));
    assert_eq!(context_goal_update(None, "s", true), Some(true));
    assert_eq!(context_goal_update(None, "s", false), Some(false));
    assert_eq!(context_goal_update(Some(safe()), "foreign", false), None);
    assert_eq!(context_goal_update(Some(safe()), "s", false), Some(false));
    assert_eq!(
        context_goal_update(
            Some(ContextGoalState {
                safe: false,
                ..safe()
            }),
            "s",
            true
        ),
        Some(false)
    );
    assert_eq!(
        context_goal_update(
            Some(ContextGoalState {
                session: None,
                safe: true
            }),
            "s",
            true
        ),
        None
    );
}

#[test]
fn context_readiness_inspects_only_an_unobserved_goal() {
    use cma_sandbox_adapter::hosted_context_goal_policy::{context_readiness, ContextReadiness};

    for transport in [false, true] {
        assert_eq!(context_readiness(Some(true), transport), ContextReadiness::Confirmed);
        assert_eq!(context_readiness(Some(false), transport), ContextReadiness::Refuse);
    }
    assert_eq!(context_readiness(None, false), ContextReadiness::Refuse);
    assert_eq!(context_readiness(None, true), ContextReadiness::InspectTransport);
}

#[test]
fn pending_prompt_considers_every_pending_call() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_pending_prompt;
    assert!(!context_pending_prompt(&[]));
    assert!(!context_pending_prompt(&[false, false]));
    assert!(context_pending_prompt(&[true, false]));
    assert!(context_pending_prompt(&[false, true]));
}

#[test]
fn busy_considers_every_observed_source() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_busy_observations;
    assert!(!context_busy_observations(0, Some(false), Some(false), Some(false)));
    assert!(context_busy_observations(1, None, None, None));
    assert!(context_busy_observations(0, Some(true), None, None));
    assert!(context_busy_observations(0, Some(false), Some(true), None));
    assert!(context_busy_observations(0, Some(false), Some(false), Some(true)));
}

#[test]
fn receipt_requires_positive_sequence_and_observed_idle() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_receipt_allowed;
    for sequence in [0, 1, u64::MAX] {
        for busy in [None, Some(true), Some(false)] {
            assert_eq!(context_receipt_allowed(sequence, busy), sequence > 0 && busy == Some(false));
        }
    }
}

#[test]
fn local_readiness_requires_confirmed_safe_idle_goal() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_local_ready;
    for busy in [false, true] {
        for safe in [None, Some(true), Some(false)] {
            assert_eq!(context_local_ready(busy, safe), !busy && safe == Some(true));
        }
    }
}

#[test]
fn refresh_keeps_absent_and_unsafe_goal_distinct() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_refresh_admitted;
    for busy in [false, true] {
        for safe in [None, Some(true), Some(false)] {
            assert_eq!(context_refresh_admitted(busy, safe), !busy && safe != Some(false));
        }
    }
}
