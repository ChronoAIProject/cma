use std::sync::Arc;

use crate::profiles::store::InMemoryProfileStore;
use crate::{Authorization, Caller, Capability, SandboxId, ServiceId, SubjectId};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::{checkpoint, retained_launch_home, sandbox};
use super::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore, SandboxStore};
use super::*;

const CREATED_AT: &str = "2026-09-05T00:00:00Z";
const BOUND_AT: &str = "2026-09-05T00:01:00Z";
const FAILED_AT: &str = "2026-09-05T00:02:00Z";
type SandboxCorruption = fn(&mut Sandbox);

#[path = "launch_service_tests/financial.rs"]
mod financial;

#[tokio::test]
async fn launch_authorities_repair_only_the_exact_post_install_failure() {
    let (service, store) = fixture();
    for (suffix, capability) in [
        ("launch", Capability::LaunchTriggers),
        ("create", Capability::CreateSandbox),
    ] {
        let failed = admit_failed(&store, suffix, &format!("launch-{suffix}"), |_| {}).await;
        let outcome = service
            .repair_service_grant_for_launch(
                &caller("owner", [capability]),
                &failed.id,
                &format!("launch-{suffix}"),
            )
            .await
            .unwrap();

        assert_eq!(
            outcome.disposition,
            SandboxLaunchCommandDisposition::Scheduled
        );
        let lease = outcome.sandbox.operation_lease().unwrap();
        failed
            .validate_operation_successor(lease, MajorOpKind::ProvisionSandbox)
            .unwrap();
        assert_eq!(lease.phase, OpExecPhase::Executing);
        let mut expected = failed;
        expected.status = SandboxStatus::Provisioning;
        expected.failure = None;
        expected.revision += 1;
        expected.updated_at.clone_from(&outcome.sandbox.updated_at);
        expected.work.ready_at.clone_from(&expected.updated_at);
        expected.hydrate_operation_lease(Some(lease.clone()));
        assert_eq!(outcome.sandbox, expected);
    }
}

#[tokio::test]
async fn launch_repair_refuses_legacy_unknown_runtime_generation() {
    let (service, store) = fixture();
    let failed = admit_failed(&store, "legacy", "launch-legacy", |value| {
        let runtime = value.runtime.as_mut().unwrap();
        runtime.provision_generation = None;
        runtime.boot_id = None;
        value.lifecycle.runtime_generation_high_water = 0;
    })
    .await;
    assert_eq!(
        service
            .repair_service_grant_for_launch(
                &caller("owner", [Capability::LaunchTriggers]),
                &failed.id,
                "launch-legacy",
            )
            .await,
        Err(SandboxServiceError::InvalidState)
    );
    assert_eq!(store.get_sandbox(&failed.id).await.unwrap(), Some(failed));
}

#[tokio::test]
async fn launch_repair_authorizes_first_and_hides_foreign_sandboxes() {
    let (service, store) = fixture();
    let failed = admit_failed(&store, "authority", "launch-authority", |_| {}).await;
    assert_eq!(
        service
            .repair_service_grant_for_launch(
                &caller("owner", []),
                &SandboxId("sbx_missing".into()),
                "",
            )
            .await,
        Err(SandboxServiceError::Forbidden)
    );
    assert_eq!(
        service
            .repair_service_grant_for_launch(
                &caller("other", [Capability::LaunchTriggers]),
                &failed.id,
                "launch-authority",
            )
            .await,
        Err(SandboxServiceError::NotFound)
    );
    for launch_id in ["", "   ", "launch\ncontrol"] {
        assert_eq!(
            service
                .repair_service_grant_for_launch(
                    &caller("owner", [Capability::LaunchTriggers]),
                    &failed.id,
                    launch_id,
                )
                .await,
            Err(SandboxServiceError::InvalidOrigin)
        );
    }
    assert_eq!(
        service
            .repair_service_grant_for_launch(
                &caller("owner", [Capability::LaunchTriggers]),
                &failed.id,
                "launch-other",
            )
            .await,
        Err(SandboxServiceError::SandboxOriginConflict)
    );
    assert_eq!(store.get_sandbox(&failed.id).await.unwrap(), Some(failed));
}

#[tokio::test]
async fn launch_repair_rejects_every_non_worker_failure_shape() {
    let (service, store) = fixture();
    let corruptions: [(&str, SandboxCorruption); 8] = [
        ("class", |value| {
            value.failure.as_mut().unwrap().class = "terminal_security".into();
        }),
        ("detail", |value| {
            value.failure.as_mut().unwrap().detail = "calendar".into();
        }),
        ("runtime", |value| value.runtime = None),
        ("credential", |value| {
            value.credential.sign_in = SandboxSignInState::Complete;
        }),
        ("work", |value| {
            value.work.attempts = 1;
        }),
        ("lifecycle", |value| value.lifecycle.next_authority = 2),
        ("replacement", |value| {
            let runtime = value.runtime.as_mut().unwrap();
            runtime.provision_generation = Some(2);
            runtime.boot_id = None;
            value.lifecycle.runtime_generation_high_water = 2;
        }),
        ("highwater", |value| {
            value.lifecycle.runtime_generation_high_water = 2
        }),
    ];
    for (suffix, corrupt) in corruptions {
        let launch_id = format!("launch-invalid-{suffix}");
        let failed = admit_failed(&store, &format!("invalid-{suffix}"), &launch_id, corrupt).await;
        assert_eq!(
            service
                .repair_service_grant_for_launch(
                    &caller("owner", [Capability::LaunchTriggers]),
                    &failed.id,
                    &launch_id,
                )
                .await,
            Err(SandboxServiceError::InvalidState),
            "accepted {suffix} corruption"
        );
        assert_eq!(store.get_sandbox(&failed.id).await.unwrap(), Some(failed));
    }
}

#[tokio::test]
async fn launch_repair_replays_only_post_install_progress_and_active_completion() {
    let (service, store) = fixture();
    let failed = admit_failed(&store, "replay", "launch-replay", |_| {}).await;
    let owner = caller("owner", [Capability::LaunchTriggers]);
    let scheduled = service
        .repair_service_grant_for_launch(&owner, &failed.id, "launch-replay")
        .await
        .unwrap();
    let replay = service
        .repair_service_grant_for_launch(&owner, &failed.id, "launch-replay")
        .await
        .unwrap();
    assert_eq!(
        replay.disposition,
        SandboxLaunchCommandDisposition::AlreadyScheduled
    );
    assert_eq!(replay.sandbox, scheduled.sandbox);

    let mut active = scheduled.sandbox;
    let ready = sandbox();
    active.status = SandboxStatus::Active;
    active.credential = ready.credential;
    active.credential.reaches = vec![ServiceId::new("github")];
    assert!(active.in_flight_operation().is_none());
    active.revision += 1;
    store
        .save_sandbox(active.revision - 1, active.clone())
        .await
        .unwrap();
    let complete = service
        .repair_service_grant_for_launch(&owner, &active.id, "launch-replay")
        .await
        .unwrap();
    assert_eq!(
        complete.disposition,
        SandboxLaunchCommandDisposition::AlreadySatisfied
    );
    assert_eq!(complete.sandbox, active);
}

#[tokio::test]
async fn launch_revive_binds_created_and_reused_origins_and_uses_trigger_cause() {
    run_launch_revival(false).await;
}

#[tokio::test]
async fn operator_stop_refuses_owner_revival_but_allows_admitted_launch_revival_once() {
    run_launch_revival(true).await;
}

async fn run_launch_revival(stopped: bool) {
    let (service, store) = fixture();
    let owner = caller(
        "owner",
        [Capability::CreateSandbox, Capability::UseOwnSandboxes],
    );
    let created = admit_paused(&store, "created", "launch-created").await;
    if stopped {
        use crate::admission::AdmissionControlStore;
        service.attach_platform_spend(store.clone());
        store
            .change(
                0,
                &SubjectId::new("operator"),
                "contain new work",
                true,
                100,
            )
            .await
            .unwrap();
        assert_eq!(
            service.revive(&owner, &created.id).await,
            Err(SandboxLifecycleCommandError::AdmissionPaused)
        );
    }
    let outcome = service
        .revive_for_launch(&owner, &created.id, "launch-created", false)
        .await
        .unwrap();
    assert_eq!(
        outcome.disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Reviving);
    let operation = outcome.sandbox.in_flight_operation().unwrap();
    created
        .validate_operation_successor(operation, MajorOpKind::ReviveSandbox)
        .unwrap();
    assert_eq!(operation.phase, OpExecPhase::Executing);
    assert_eq!(
        outcome.sandbox.retained_runtime_binding(),
        created.retained_runtime_binding()
    );
    let replay = service
        .revive_for_launch(&owner, &created.id, "launch-created", false)
        .await
        .unwrap();
    assert_eq!(
        replay.disposition,
        SandboxLaunchCommandDisposition::AlreadyScheduled
    );

    assert_eq!(replay.sandbox.in_flight_operation(), Some(operation));

    let manual = manual_paused("manual");
    store.create_sandbox(manual.clone()).await.unwrap();
    assert_eq!(
        service
            .revive_for_launch(&owner, &manual.id, "launch-reusing-manual", true)
            .await
            .unwrap()
            .disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
    let older = admit_paused(&store, "older", "launch-older").await;
    assert_eq!(
        service
            .revive_for_launch(&owner, &older.id, "launch-new", true)
            .await
            .unwrap()
            .disposition,
        SandboxLaunchCommandDisposition::Scheduled
    );
}

#[tokio::test]
async fn launch_revive_rejects_wrong_origin_without_broadening_public_revive() {
    let (service, store) = fixture();
    let paused = admit_paused(&store, "wrong-origin", "launch-old").await;
    let launcher = caller("owner", [Capability::LaunchTriggers]);
    assert_eq!(
        service
            .revive_for_launch(&launcher, &paused.id, "launch-new", false)
            .await,
        Err(SandboxServiceError::SandboxOriginConflict)
    );
    assert_eq!(
        service.revive(&launcher, &paused.id).await,
        Err(SandboxLifecycleCommandError::Forbidden)
    );
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(paused));
}

#[tokio::test]
async fn launch_revive_treats_an_active_owned_sandbox_as_satisfied() {
    let (service, store) = fixture();
    let mut active = sandbox();
    active.id = SandboxId("sbx_launch_active_reuse".into());
    active.name = "launch-active-reuse".into();
    active.credential.reaches = vec![ServiceId::new("github")];
    active.work = SandboxWorkState::settled(FAILED_AT.into());
    active.revision = 1;
    store.create_sandbox(active.clone()).await.unwrap();

    let outcome = service
        .revive_for_launch(
            &caller("owner", [Capability::LaunchTriggers]),
            &active.id,
            "launch-active-reuse",
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        outcome.disposition,
        SandboxLaunchCommandDisposition::AlreadySatisfied
    );
    assert_eq!(outcome.sandbox, active);
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
}

fn fixture() -> (Arc<SandboxService>, Arc<InMemorySandboxStore>) {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        profiles,
        SandboxPolicy::default(),
        Arc::new(crate::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    (service, store)
}

fn caller(subject: &str, capabilities: impl IntoIterator<Item = Capability>) -> Caller {
    Caller::new(SubjectId::new(subject), Authorization::new(capabilities))
}

async fn admit_failed(
    store: &InMemorySandboxStore,
    suffix: &str,
    launch_id: &str,
    mutate: fn(&mut Sandbox),
) -> Sandbox {
    let fresh = fresh_launch_sandbox(suffix, launch_id);
    admit(store, fresh.clone()).await;
    let mut failed = fresh;
    failed.status = SandboxStatus::Failed;
    failed.failure = Some(TypedFailure {
        class: "service_not_granted".into(),
        detail: "github".into(),
    });
    failed.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_id: format!("runtime-{suffix}"),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: BOUND_AT.into(),
    });
    failed.lifecycle.runtime_generation_high_water = 1;
    failed.lifecycle.home = Some(Box::new(retained_launch_home(&failed.id)));
    failed.work = SandboxWorkState::settled(FAILED_AT.into());
    failed.work.execution = Some(ProvisioningExecution::default());
    let admitted_at_ms =
        i64::try_from(crate::seconds_from_rfc3339(CREATED_AT).unwrap()).unwrap() * 1000;
    failed.hydrate_operation_lease(ActiveOpLease::successor(
        failed.operation_lease(),
        format!("fixture-provision-{suffix}"),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        admitted_at_ms,
    ));
    assert!(failed.operation_lease().is_some());
    failed.updated_at = FAILED_AT.into();
    failed.revision = 2;
    mutate(&mut failed);
    failed.validate().unwrap();
    store.save_sandbox(1, failed.clone()).await.unwrap();
    failed
}

async fn admit_paused(store: &InMemorySandboxStore, suffix: &str, launch_id: &str) -> Sandbox {
    let fresh = fresh_launch_sandbox(suffix, launch_id);
    admit(store, fresh.clone()).await;
    let mut paused = fresh;
    paused.status = SandboxStatus::Paused;
    let reaches = paused.credential.reaches.clone();
    paused.credential = sandbox().credential;
    paused.credential.reaches = reaches;
    paused.work = SandboxWorkState::settled(FAILED_AT.into());
    paused.lifecycle.checkpoints.latest = Some(checkpoint(1, BOUND_AT));
    paused.lifecycle.home = Some(Box::new(retained_launch_home(&paused.id)));
    paused.lifecycle.runtime_generation_high_water = 1;
    paused.lifecycle.suspended_runtime = Some(Box::new(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: format!("runtime-{suffix}"),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: BOUND_AT.into(),
    }));
    paused.lifecycle.home_recovery = paused.lifecycle.select_home_recovery().unwrap();
    paused.updated_at = FAILED_AT.into();
    paused.revision = 2;
    paused.validate().unwrap();
    store.save_sandbox(1, paused.clone()).await.unwrap();
    paused
}

async fn admit(store: &InMemorySandboxStore, sandbox: Sandbox) {
    let name = sandbox.name.clone();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                sandbox,
                SandboxAdmissionName::Exact(name),
                100,
                CREATED_AT.into(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
}

fn fresh_launch_sandbox(suffix: &str, launch_id: &str) -> Sandbox {
    let mut value = sandbox();
    value.id = SandboxId(format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.origin = SandboxOrigin::Trigger {
        launch_id: launch_id.into(),
    };
    value.profile.content.service_scopes = vec![ServiceId::new("github")];
    value.status = SandboxStatus::Provisioning;
    value.failure = None;
    value.runtime = None;
    value.credential.reaches = vec![ServiceId::new("github")];
    value.credential.key_generation = 0;
    value.credential.delivered = false;
    value.credential.current = None;
    value.credential.pending = None;
    value.credential.revoke_debt.clear();
    value.work = SandboxWorkState::settled(CREATED_AT.into());
    value.lifecycle = Default::default();
    value.last_activity_at = CREATED_AT.into();
    value.created_at = CREATED_AT.into();
    value.updated_at = CREATED_AT.into();
    value.revision = 1;
    value
}

fn manual_paused(suffix: &str) -> Sandbox {
    let mut value = sandbox();
    value.id = SandboxId(format!("sbx_launch_{suffix}"));
    value.name = format!("launch-{suffix}");
    value.status = SandboxStatus::Paused;
    let mut suspended = value.runtime.take().unwrap();
    suspended.provision_generation = Some(1);
    suspended.boot_id = Some("a".repeat(32));
    value.lifecycle.home = Some(Box::new(retained_launch_home(&value.id)));
    value.lifecycle.runtime_generation_high_water = 1;
    value.lifecycle.suspended_runtime = Some(Box::new(suspended));
    value.lifecycle.home_recovery = value.lifecycle.select_home_recovery().unwrap();
    value.work = SandboxWorkState::settled(FAILED_AT.into());
    value.lifecycle.checkpoints.latest = Some(checkpoint(2, BOUND_AT));
    value.revision = 1;
    value
}
