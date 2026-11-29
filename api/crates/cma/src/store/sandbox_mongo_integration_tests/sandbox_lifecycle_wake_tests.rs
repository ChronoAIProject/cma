use super::*;
use crate::store::admission_wake_test_support::CommitGate;
use futures_util::FutureExt;
use std::time::{Duration, SystemTime};

use cma_am_auth::auth::service_authorization::RetirementWake;
use layer2_core::sandbox::RetirementCredentialRecovery;

async fn retirement_owner(
    client: &Client,
    database: &str,
) -> (
    crate::store::MongoAuthStore,
    crate::auth::persistence::SubjectAuthState,
) {
    use crate::auth::{
        persistence::{AuthStore, SubjectAuthState},
        profile::Profile,
    };
    let key = crate::store::encryption::AuthEncryptionKey::from_base64(
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    let auth = crate::store::MongoAuthStore::open(client, database, "retirement-wake-test", &key)
        .await
        .unwrap();
    let owner = SubjectAuthState::new(
        SubjectId::new("owner"),
        Authorization::none(),
        Profile::default(),
        None,
    );
    assert!(auth.insert_subject(owner.clone()).await.unwrap());
    (auth, owner)
}

async fn retiring_row(
    store: &MongoSandboxStore,
    id: &str,
    owner: &str,
    recovery: Option<RetirementCredentialRecovery>,
    legacy_stop: bool,
) -> Sandbox {
    let mut original = sandbox(id);
    original.owner = SubjectId::new(owner);
    original.name = id.into();
    original.status = SandboxStatus::Paused;
    original.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
    original.lifecycle.checkpoints.latest = Some(checkpoint(7));
    store.create_sandbox(original.clone()).await.unwrap();
    let mut retiring = original.clone();
    retiring.begin_retirement(NOW.into()).unwrap();
    retiring.work.ready_at = if legacy_stop {
        "9999-12-31T23:59:59Z"
    } else {
        "2100-10-06T00:00:00Z"
    }
    .into();
    retiring.work.retirement_credential_recovery = recovery;
    let event = if legacy_stop {
        SandboxEventKind::WorkStepFailed {
            step: SandboxWorkStep::StopAgents,
            failure: TypedFailure {
                class: "terminal_security".into(),
                detail: "credential authority was refused".into(),
            },
        }
    } else {
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Retiring,
        }
    };
    store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: original.revision,
            sandbox: Box::new(retiring.clone()),
            event_at: NOW.into(),
            event,
        })
        .await
        .unwrap();
    retiring
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_reauthorization_wakes_only_the_owners_parked_retirement() {
    let (client, name) = database("retirement_wake").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, owner) = retirement_owner(&client, &name).await;
    let recovery = RetirementCredentialRecovery {
        newer_than_ms: 40,
        expected_scope: [1; 32],
        previous_token_generation: Some(5),
        authorization_updated: false,
        admitted: None,
    };
    let parked = retiring_row(
        &store,
        "sbx_retirement_wake_parked",
        "owner",
        Some(recovery),
        false,
    )
    .await;
    let other = retiring_row(
        &store,
        "sbx_retirement_wake_other",
        "other",
        Some(recovery),
        false,
    )
    .await;
    let ordinary = retiring_row(&store, "sbx_retirement_wake_ordinary", "owner", None, false).await;
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    store.wake_retirement(&owner.subject).await.unwrap();
    assert!(store
        .retirement_wake_admitted
        .notified()
        .now_or_never()
        .is_some());
    assert_eq!(
        store.get_sandbox(&parked.id).await.unwrap(),
        Some(parked.clone())
    );
    let now = SystemTime::now();
    assert_eq!(store.run_retirement_wake(now).await.unwrap(), 1);
    let mut expected = parked.clone();
    expected.revision += 1;
    expected.work.ready_at = layer2_core::rfc3339_at(now);
    expected
        .work
        .retirement_credential_recovery
        .as_mut()
        .unwrap()
        .authorization_updated = true;
    assert_eq!(store.get_sandbox(&parked.id).await.unwrap(), Some(expected));
    assert_eq!(store.get_sandbox(&other.id).await.unwrap(), Some(other));
    assert_eq!(
        store.get_sandbox(&ordinary.id).await.unwrap(),
        Some(ordinary)
    );
    assert!(store.sandbox_admitted.notified().now_or_never().is_some());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_reauthorization_resumes_legacy_wake_after_worker_replacement() {
    use crate::auth::persistence::AuthStore;

    let (client, name) = database("retirement_resume").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (auth, owner) = retirement_owner(&client, &name).await;
    let first = retiring_row(&store, "sbx_wake_legacy_first", "owner", None, true).await;
    let later = retiring_row(&store, "sbx_wake_legacy_later", "owner", None, true).await;
    store.wake_retirement(&owner.subject).await.unwrap();
    let now = SystemTime::now();
    assert_eq!(store.run_retirement_wake_page(now, 1).await.unwrap(), 1);
    let first_awake = store.get_sandbox(&first.id).await.unwrap().unwrap();
    assert_eq!(first_awake.work.ready_at, layer2_core::rfc3339_at(now));
    assert_eq!(
        store.get_sandbox(&later.id).await.unwrap(),
        Some(later.clone())
    );
    drop(store);

    let mut refreshed = owner.clone();
    refreshed.revision += 1;
    assert!(auth
        .replace_subject(&owner.incarnation, owner.revision, refreshed.clone())
        .await
        .unwrap());
    let current = auth.subject(&owner.subject).await.unwrap().unwrap();
    assert_eq!(current.revision, refreshed.revision);
    assert_eq!(current.incarnation, refreshed.incarnation);
    let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(replacement.run_retirement_wake(now).await.unwrap(), 1);
    let later_awake = replacement.get_sandbox(&later.id).await.unwrap().unwrap();
    assert_eq!(later_awake.work.step, SandboxWorkStep::StopAgents);
    assert_eq!(later_awake.work.ready_at, layer2_core::rfc3339_at(now));
    assert!(
        later_awake
            .work
            .retirement_credential_recovery
            .unwrap()
            .authorization_updated
    );
    assert_eq!(
        replacement.get_sandbox(&first.id).await.unwrap(),
        Some(first_awake)
    );
    assert_eq!(replacement.run_retirement_wake(now).await.unwrap(), 0);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn lifecycle_admission_wake_follows_committed_pause_resume_and_delete_only() {
    for action in ["pause", "revive", "delete"] {
        let gate = Arc::new(CommitGate::default());
        let client = gate.client().await;
        let database = format!("cma_lifecycle_wake_{}", uuid::Uuid::new_v4().simple());
        let store = MongoSandboxStore::open(&client, &database).await.unwrap();
        let wake = store.sandbox_admitted.clone();
        let mut original = sandbox(&format!("sbx_wake_{action}"));
        if action == "revive" {
            original.status = SandboxStatus::Paused;
            original.runtime = None;
            original.work = SandboxWorkState::new(SandboxWorkStep::None, NOW.into());
            original.lifecycle.checkpoints.latest = Some(checkpoint(7));
        }
        store.create_sandbox(original.clone()).await.unwrap();
        assert!(wake.notified().now_or_never().is_none());
        let mut invalid = original.clone();
        invalid.begin_retirement(MINUTE.into()).unwrap();
        assert!(store
            .commit(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision: 999,
                sandbox: Box::new(invalid),
                event_at: MINUTE.into(),
                event: SandboxEventKind::StatusChanged {
                    from: original.status,
                    to: SandboxStatus::Retiring,
                },
            })
            .await
            .is_err());
        assert!(wake.notified().now_or_never().is_none());
        let writer = store.clone();
        let input = original.clone();
        gate.arm();
        let task = tokio::spawn(async move {
            if action == "delete" {
                let mut next = input.clone();
                next.begin_retirement(MINUTE.into()).unwrap();
                writer
                    .commit(SandboxTransaction::SaveSandboxAndAppend {
                        command_revival: None,
                        released_runtime: None,
                        expected_revision: input.revision,
                        sandbox: Box::new(next),
                        event_at: MINUTE.into(),
                        event: SandboxEventKind::StatusChanged {
                            from: input.status,
                            to: SandboxStatus::Retiring,
                        },
                    })
                    .await
                    .unwrap();
            } else {
                let command = if action == "pause" {
                    SandboxLifecycleCommand::pause(input.id, input.owner, MINUTE.into(), None)
                } else {
                    SandboxLifecycleCommand::revive(
                        input.id,
                        input.owner,
                        MINUTE.into(),
                        SandboxReviveCause::ExplicitRequest,
                    )
                };
                assert!(matches!(
                    writer.schedule_sandbox_lifecycle(command).await.unwrap(),
                    SandboxLifecycleCommandResult::Accepted(_)
                ));
            }
        });
        tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
            .await
            .unwrap();
        let premature = wake.notified().now_or_never().is_some();
        let before = store.get_sandbox(&original.id).await.unwrap().unwrap();
        gate.release();
        task.await.unwrap();
        assert!(!premature, "{action} cannot wake before durable commit");
        assert_eq!(before, original);
        assert!(wake.notified().now_or_never().is_some(), "{action}");
        assert!(wake.notified().now_or_never().is_none());
        let next = store.get_sandbox(&original.id).await.unwrap().unwrap();
        assert_ne!(next.status, original.status);
        assert!(next.work.is_due(MINUTE));
        assert!(store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                original.id,
                SubjectId::new("wrong-owner"),
                MINUTE.into(),
                None,
            ))
            .await
            .is_err());
        assert!(wake.notified().now_or_never().is_none());
        client.database(&database).drop().await.unwrap();
        client.shutdown().await;
    }
}
