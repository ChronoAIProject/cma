//! Domain proposals only; positive current-publication proof belongs to Mongo.
use super::*;
use crate::sandbox::agent_capacity_recovery::activation::RecoveryActivation;

async fn completed() -> (Fixture, RecoveryWork) {
    let store = Store::new(Fixture::new());
    let service = enabled(store.clone(), Runtime::default());
    let caller = store.caller();
    let request = store.request();
    service.admit(&caller, &request).await.unwrap();
    service
        .resume(&caller, &request, "original", NOW, LATER, EXPIRES)
        .await
        .unwrap();
    let state = store.0.lock().unwrap();
    (state.fixture.clone(), state.work.clone().unwrap())
}

#[tokio::test]
async fn current_activation_keeps_original_result_and_requires_current_native_state() {
    let (mut fixture, original) = completed().await;
    let serialized = serde_json::to_vec(&original).unwrap();
    fixture.agent.revision += 1;
    fixture.agent.conversation.last_seq += 1;
    fixture.agent.conversation.active_turn = Some(fixture.agent.conversation.last_seq);
    fixture.agent.status = AgentStatus::Working;
    fixture.agent.work.next_fence += 2;
    fixture.agent.conversation.managed_guidance_revision += 1;
    assert!(RecoveryActivation::capture(&fixture.context(), &original).is_err());
    let activation = RecoveryActivation::capture_current(&fixture.context(), &original).unwrap();
    assert_eq!(
        serde_json::to_vec(activation.completed()).unwrap(),
        serialized
    );
    assert_eq!(
        activation.target().active_turn,
        fixture.agent.conversation.active_turn
    );
    assert_ne!(
        activation.target().input_sha256,
        original.target.input_sha256
    );
    assert_eq!(activation.writer_fence(), fixture.agent.work.next_fence - 1);
    let confirmation = RecoveryConfirmation {
        operation_key: original.request.key().unwrap(),
        target: activation.target().clone(),
        authority_fence: activation.writer_fence(),
        native_state: ConfirmedNativeState::Working,
    };
    activation.require_confirmation(&confirmation).unwrap();
    for variant in 0..4 {
        let mut stale = confirmation.clone();
        match variant {
            0 => stale.target = original.target.clone(),
            1 => stale.authority_fence = original.next_fence - 1,
            2 => stale.native_state = ConfirmedNativeState::Idle,
            _ => stale.target.input_sha256 = original.target.input_sha256.clone(),
        }
        assert_eq!(
            activation.require_confirmation(&stale),
            Err(RecoveryError::InvalidEvidence)
        );
    }
}

#[tokio::test]
async fn current_activation_refuses_changed_native_identity_parent_intent_and_fence_regression() {
    let (fixture, original) = completed().await;
    let changes: [fn(&mut Fixture); 10] = [
        |f| f.agent.conversation.conversation_id = Some("replacement".into()),
        |f| f.agent.conversation.runtime_generation = Some(99),
        |f| f.sandbox.runtime.as_mut().unwrap().boot_id = Some("b".repeat(32)),
        |f| f.agent.work.original_open.as_mut().unwrap().request_sha256 = "0".repeat(64),
        |f| f.sandbox.status = SandboxStatus::Retiring,
        |f| f.sandbox.status = SandboxStatus::Rotating,
        |f| f.agent.work.next_fence -= 1,
        |f| {
            f.agent
                .hydrate_operation_lease(Some(agent_lease(MajorOpKind::StartAgent, NOW)))
        },
        |f| f.agent.requested_stop_reason = Some(AgentStopReason::Owner),
        |f| {
            f.agent
                .hydrate_operation_lease(Some(agent_lease(MajorOpKind::Turn, LATER)));
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = fixture.clone();
        changed.agent.revision += 1;
        change(&mut changed);
        assert!(
            RecoveryActivation::capture_current(&changed.context(), &original).is_err(),
            "variant {index}"
        );
    }
}

#[tokio::test]
async fn current_activation_changes_when_authority_advances_during_native_io() {
    let (mut fixture, original) = completed().await;
    let before = RecoveryActivation::capture_current(&fixture.context(), &original).unwrap();
    fixture.agent.revision += 1;
    fixture.agent.work.next_fence += 1;
    let after = RecoveryActivation::capture_current(&fixture.context(), &original).unwrap();
    assert_ne!(
        before, after,
        "worker must refuse the attachment on recapture"
    );
    assert_eq!(before.completed(), after.completed());
}

#[tokio::test]
async fn completed_activation_allows_only_verified_output_progress() {
    let (mut fixture, work) = completed().await;
    fixture.agent.revision += 1;
    fixture.agent.conversation.last_seq += 1;
    fixture.agent.conversation.active_turn = Some(fixture.agent.conversation.last_seq);
    fixture.agent.status = AgentStatus::Working;
    let original = RecoveryActivation::capture_current(&fixture.context(), &work).unwrap();
    let base = fixture.clone();
    assert!(original.accepts_readback(&original, false));

    fixture.agent.conversation.last_seq += 1;
    let progressed = RecoveryActivation::capture_current(&fixture.context(), &work).unwrap();
    assert!(!original.accepts_readback(&progressed, false));
    assert!(original.accepts_readback(&progressed, true));
    assert!(!progressed.accepts_readback(&original, true));

    let mut later_base = base.clone();
    later_base.agent.work.next_fence += 1;
    let later_writer = RecoveryActivation::capture_current(&later_base.context(), &work).unwrap();
    assert!(!original.accepts_readback(&later_writer, true));

    fixture.agent.work.next_fence += 1;
    let later_writer_after_progress =
        RecoveryActivation::capture_current(&fixture.context(), &work).unwrap();
    assert!(!original.accepts_readback(&later_writer_after_progress, true));

    let mut rewound = base.clone();
    rewound.agent.revision = original.agent().revision - 1;
    let rewound = RecoveryActivation::capture_current(&rewound.context(), &work).unwrap();
    assert!(!original.accepts_readback(&rewound, true));

    let mut retimed = base.clone();
    retimed.agent.updated_at = EXPIRES.into();
    let retimed = RecoveryActivation::capture_current(&retimed.context(), &work).unwrap();
    assert!(!original.accepts_readback(&retimed, false));
    assert!(original.accepts_readback(&retimed, true));

    let mut other_work = work.clone();
    other_work.revision += 1;
    let other_work = RecoveryActivation::capture_current(&base.context(), &other_work).unwrap();
    assert!(!original.accepts_readback(&other_work, true));

    let mut other_target = base.clone();
    other_target.agent.conversation.managed_guidance_revision += 1;
    let other_target = RecoveryActivation::capture_current(&other_target.context(), &work).unwrap();
    assert_ne!(original.target(), other_target.target());
    assert!(!original.accepts_readback(&other_target, true));

    let mut renamed = base.clone();
    renamed.agent.title = Some("renamed".into());
    let renamed = RecoveryActivation::capture_current(&renamed.context(), &work).unwrap();
    assert!(!original.accepts_readback(&renamed, true));
}

#[tokio::test]
async fn activation_comparison_matches_the_original_record_equality() {
    let (mut fixture, work) = completed().await;
    fixture.agent.revision += 1;
    fixture.agent.conversation.last_seq += 1;
    fixture.agent.conversation.active_turn = Some(fixture.agent.conversation.last_seq);
    fixture.agent.status = AgentStatus::Working;
    let original = RecoveryActivation::capture_current(&fixture.context(), &work).unwrap();

    let compare = |current: &RecoveryActivation| {
        let mut normalized = current.agent().clone();
        normalized.revision = original.agent().revision;
        normalized.conversation.last_seq = original.agent().conversation.last_seq;
        normalized.updated_at.clone_from(&original.agent().updated_at);
        for control in [false, true] {
            let expected = current == &original
                || (control
                    && current.completed() == original.completed()
                    && current.target() == original.target()
                    && current.agent().work.next_fence == original.agent().work.next_fence
                    && &normalized == original.agent()
                    && current.agent().revision >= original.agent().revision
                    && current.agent().conversation.last_seq
                        >= original.agent().conversation.last_seq);
            assert_eq!(original.accepts_readback(current, control), expected);
        }
    };

    compare(&original);
    let changes: [fn(&mut Fixture); 8] = [
        |value| value.agent.revision += 1,
        |value| value.agent.revision -= 1,
        |value| value.agent.conversation.last_seq += 1,
        |value| value.agent.work.next_fence += 1,
        |value| value.agent.updated_at = EXPIRES.into(),
        |value| value.agent.title = Some("different title".into()),
        |value| value.agent.conversation.managed_guidance_revision += 1,
        |value| value.agent.work.attempts += 1,
    ];
    for change in changes {
        let mut changed = fixture.clone();
        change(&mut changed);
        let current = RecoveryActivation::capture_current(&changed.context(), &work).unwrap();
        compare(&current);
    }

    let mut changed_work = work;
    changed_work.revision += 1;
    let current = RecoveryActivation::capture_current(&fixture.context(), &changed_work).unwrap();
    compare(&current);
}
