use super::*;
use crate::mutation_ledger::{Descendants, MutationLifetime, MutationScope};
use crate::supervisor::indexed_tests::fixture::retained_config;
use crate::writer_fence::SupervisorBoundary;
use layer3_adapter::owner_protocol::{
    OwnerConfirmation, TransportOwner, OWNER_PROTOCOL_VERSION, RECEIVER_LEASE_MS,
};
use layer3_adapter::wire::v4::MutationRefusal;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

async fn confirmed_owner(supervisor: &Supervisor, epoch: u64) -> OwnerSession {
    let owner = TransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        epoch,
        instance_id: format!("instance-{epoch}"),
        agent_id: "agent".into(),
    };
    let registry = &supervisor.manager_ownership;
    let challenge = registry.challenge(owner.clone()).await.unwrap();
    registry
        .confirm(OwnerConfirmation {
            owner: owner.clone(),
            nonce: challenge.nonce,
        })
        .await
        .unwrap();
    registry.session("agent", Some(owner)).await.unwrap()
}

fn fixture_mutation() -> Mutation {
    Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: "agent".into(),
        },
        action: "fixture_effect",
        rt_op_id: "1".repeat(64),
        originating_fence: 1,
        fingerprint: [1; 32],
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: Some("project".into()),
        historical_worktree: Some("agent".into()),
    }
}

#[tokio::test]
async fn dispatch_checks_preserve_corrected_retry_and_fence_settled_success() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-dispatch-checks-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let owner = confirmed_owner(&supervisor, 1).await;
    let dispatch = |fence, mutation, valid| {
        supervisor.dispatch_mutation_checked(
            fence,
            mutation,
            valid,
            Some(&owner),
            |_, _, started, valid| {
                Box::pin(async move {
                    assert!(!started && valid);
                    Ok(Ok(serde_json::json!({"accepted": true})))
                })
            },
            Some(MutationChecks::<bool, serde_json::Value> {
                before_admission: |_, valid| {
                    if *valid {
                        Ok(())
                    } else {
                        Err(RuntimeError::rejected("invalid_plan", "fixture refusal"))
                    }
                },
                on_replay: |_, _, receipt| {
                    Box::pin(async move {
                        assert_eq!(receipt["accepted"], true);
                        Err(RuntimeError::rejected("stale_receipt", "fixture refusal"))
                    })
                },
            }),
        )
    };
    let good = fixture_mutation();
    let mut bad = good.clone();
    bad.fingerprint = [2; 32];
    assert_eq!(
        dispatch(1, bad.clone(), false).await.unwrap_err().code,
        "invalid_plan"
    );
    assert_eq!(
        dispatch(1, good.clone(), true).await.unwrap().unwrap()["accepted"],
        true
    );
    assert_eq!(
        dispatch(2, good.clone(), true).await.unwrap_err().code,
        "stale_receipt"
    );
    assert_eq!(
        dispatch(1, bad, false).await.unwrap(),
        Err(MutationRefusal::StaleFence { current_fence: 2 })
    );
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn expired_receiver_cannot_acknowledge_a_completed_effect() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-expired-receiver-{}", uuid::Uuid::new_v4()));
    let supervisor = Supervisor::start(retained_config(&root), SupervisorBoundary::default())
        .await
        .unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let effect: MutationExecutor<Arc<AtomicUsize>, serde_json::Value> =
        |_supervisor, _permit, started, attempts| {
            Box::pin(async move {
                assert!(!started);
                let sequence = attempts.fetch_add(1, Ordering::Relaxed) + 1;
                tokio::time::pause();
                tokio::time::advance(Duration::from_millis(RECEIVER_LEASE_MS)).await;
                tokio::time::resume();
                Ok(Ok(serde_json::json!({"effect_sequence": sequence})))
            })
        };
    let mutation = fixture_mutation();

    let original = confirmed_owner(&supervisor, 1).await;
    let expired = supervisor
        .dispatch_mutation(
            1,
            mutation.clone(),
            attempts.clone(),
            Some(&original),
            effect,
        )
        .await
        .unwrap_err();
    assert_eq!(expired.code, "manager_ownership_stale");
    assert_eq!(attempts.load(Ordering::Relaxed), 1);

    let current = confirmed_owner(&supervisor, 2).await;
    let receipt = supervisor
        .dispatch_mutation(2, mutation, attempts.clone(), Some(&current), effect)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt, serde_json::json!({"effect_sequence": 1}));
    assert_eq!(attempts.load(Ordering::Relaxed), 1);
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn superseded_inflight_mutation_aborts_promptly_to_unblock_takeover_confirm() {
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("cma-superseded-effect-{}", uuid::Uuid::new_v4()));
    let supervisor = Arc::new(
        Supervisor::start(retained_config(&root), SupervisorBoundary::default())
            .await
            .unwrap(),
    );
    let original = confirmed_owner(&supervisor, 1).await;
    let entered = Arc::new(tokio::sync::Notify::new());
    let mutation = fixture_mutation();
    let stalled_supervisor = Arc::clone(&supervisor);
    let stalled_mutation = mutation.clone();
    let stalled_entered = Arc::clone(&entered);
    let stalled = tokio::spawn(async move {
        stalled_supervisor
            .dispatch_mutation(
                1,
                stalled_mutation,
                stalled_entered,
                Some(&original),
                |_supervisor, _permit, started, entered| {
                    Box::pin(async move {
                        assert!(!started);
                        entered.notify_one();
                        std::future::pending::<Fenced<serde_json::Value>>().await
                    })
                },
            )
            .await
    });
    entered.notified().await;

    let current = tokio::time::timeout(Duration::from_secs(2), confirmed_owner(&supervisor, 2))
        .await
        .expect("takeover confirmation must not block on superseded in-flight effect");
    let aborted = stalled.await.unwrap().unwrap_err();
    assert_eq!(aborted.code, "manager_ownership_stale");

    let receipt = supervisor
        .dispatch_mutation(
            2,
            mutation,
            (),
            Some(&current),
            |_supervisor, _permit, started, ()| {
                Box::pin(async move {
                    assert!(started);
                    Ok(Ok(serde_json::json!({"recovered": true})))
                })
            },
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt, serde_json::json!({"recovered": true}));
    drop(supervisor);
    std::fs::remove_dir_all(root).unwrap();
}
