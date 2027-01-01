use cma_sandbox_adapter::hosted_context_goal_policy::{
    context_goal_safe, context_goal_update, context_goal_update_kind, context_refresh_refusal,
    ContextGoalState, RefreshError, RefreshRefusal,
};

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

#[test]
fn refresh_identity_has_original_path_and_model_bounds() {
    use cma_sandbox_adapter::hosted_context_goal_policy::context_refresh_identity_valid;
    assert!(context_refresh_identity_valid(b"/", 1));
    assert!(!context_refresh_identity_valid(b"relative", 1));
    assert!(!context_refresh_identity_valid(b"/late\0", 1));
    assert!(!context_refresh_identity_valid(b"/", 0));
    let mut boundary = vec![b'x'; 4096];
    boundary[0] = b'/';
    assert!(context_refresh_identity_valid(&boundary, 1));
    boundary.push(b'x');
    assert!(!context_refresh_identity_valid(&boundary, 1));
}

#[test]
fn refresh_probe_and_loaded_identity_preserve_original_optional_fields() {
    use cma_sandbox_adapter::hosted_context_goal_policy::{context_loaded_session_matches, context_remote_probe_allowed};
    for service in [true, false] {
        for absent in [None, Some(true), Some(false)] {
            assert_eq!(context_remote_probe_allowed(service, absent), service && absent == Some(true));
        }
    }
    assert!(context_loaded_session_matches("s", None));
    assert!(context_loaded_session_matches("s", Some("s")));
    assert!(!context_loaded_session_matches("s", Some("S")));
    assert!(!context_loaded_session_matches("s", Some("")));
}

#[test]
fn actual_goal_owner_keeps_original_frame_and_sticky_veto() {
    use cma_sandbox_adapter::hosted_context_goal::{ContextGoalFrame, Observation};
    use serde_json::{json, Value};
    use std::sync::Arc;

    struct Frame {
        value: Arc<Value>,
        share: bool,
    }
    impl std::ops::Deref for Frame {
        type Target = Value;
        fn deref(&self) -> &Value {
            &self.value
        }
    }
    impl ContextGoalFrame for Frame {
        fn shared_context_frame(&self) -> Option<Self> {
            self.share.then(|| Self {
                value: self.value.clone(),
                share: true,
            })
        }
    }

    let frame = |session: &str, goal: Value, share| Frame {
        value: Arc::new(json!({"params": {"sessionId":session,"update":{
            "sessionUpdate":"session_info_update","_meta":{"goal":goal}
        }}})),
        share,
    };
    for share in [false, true] {
        let first = frame("session", Value::Null, share);
        let owner = Arc::downgrade(&first.value);
        let mut observed = None;
        Observation::read(&first).unwrap().record(&mut observed);
        assert!(observed.as_ref().unwrap().is_safe_for("session"));
        assert!(!observed.as_ref().unwrap().is_safe_for("other"));
        drop(first);
        assert_eq!(owner.upgrade().is_some(), share);

        let foreign = frame("other", json!({"active":true}), share);
        Observation::read(&foreign).unwrap().record(&mut observed);
        assert!(observed.as_ref().unwrap().is_safe_for("session"));
        let active = frame("session", json!({"active":true}), share);
        Observation::read(&active).unwrap().record(&mut observed);
        assert!(!observed.as_ref().unwrap().is_safe_for("session"));
        let null = frame("session", Value::Null, share);
        Observation::read(&null).unwrap().record(&mut observed);
        assert!(!observed.as_ref().unwrap().is_safe_for("session"));
        drop(observed);
        assert!(owner.upgrade().is_none());

        let malformed = Frame { value: Arc::new(json!({"params": {"sessionId":false}})), share };
        assert!(Observation::read(&malformed).is_none());
    }
}

#[test]
fn refresh_refusal_preserves_exact_category_and_message() {
    for (reason, expected) in [
        (RefreshRefusal::Busy, RefreshError::Conflict("conversation must settle before managed context refresh")),
        (RefreshRefusal::MissingWriter, RefreshError::Unsupported("runtime has no retained context writer")),
        (RefreshRefusal::InvalidIdentity, RefreshError::Unsupported("retained context identity is invalid")),
        (RefreshRefusal::ReloadBusy, RefreshError::Conflict("conversation became busy before managed context reload")),
        (RefreshRefusal::LoadedDifferentSession, RefreshError::Rejected("managed refresh loaded another conversation")),
        (RefreshRefusal::ActiveSessionChanged, RefreshError::Rejected("managed refresh changed conversation identity")),
        (RefreshRefusal::Unconfirmed, RefreshError::Unavailable("managed context refresh is not confirmed")),
    ] {
        assert_eq!(context_refresh_refusal(reason), expected);
    }
}
