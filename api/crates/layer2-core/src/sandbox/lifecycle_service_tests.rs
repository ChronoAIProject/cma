use std::sync::Arc;

use crate::profiles::store::InMemoryProfileStore;
use crate::{Authorization, Caller, Capability, SubjectId};

use super::lifecycle_test_support::sandbox;
use super::runtime_update_test_support::native;
use super::store::SandboxStore;
use super::*;

#[tokio::test]
async fn owner_pause_and_revive_expose_typed_idempotent_outcomes() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        profiles,
        SandboxPolicy::default(),
        Arc::new(crate::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let owner = caller("owner", [Capability::UseOwnSandboxes]);
    let active = stored_sandbox();
    store.create_sandbox(active.clone()).await.unwrap();

    let scheduled = service.pause(&owner, &active.id).await.unwrap();
    assert_eq!(
        scheduled.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(scheduled.sandbox.status, SandboxStatus::Pausing);
    let replay = service.pause(&owner, &active.id).await.unwrap();
    assert_eq!(
        replay.disposition,
        SandboxLifecycleCommandDisposition::AlreadyScheduled
    );
    assert_eq!(replay.sandbox, scheduled.sandbox);

    let paused = stored_paused_sandbox();
    store.create_sandbox(paused.clone()).await.unwrap();
    let revived = service.revive(&owner, &paused.id).await.unwrap();
    assert_eq!(
        revived.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(revived.sandbox.status, SandboxStatus::Reviving);
    assert_eq!(revived.sandbox.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        revived.sandbox.retained_runtime_binding(),
        paused.lifecycle.suspended_runtime.as_deref()
    );
    assert_eq!(
        revived
            .sandbox
            .retained_home_recovery()
            .unwrap()
            .source_generation,
        paused.lifecycle.runtime_generation_high_water
    );
    assert!(matches!(
        revived.sandbox.lifecycle.operation,
        Some(SandboxLifecycleOperation::Revive {
            cause: SandboxReviveCause::ExplicitRequest,
            ..
        })
    ));
    let replay = service.revive(&owner, &paused.id).await.unwrap();
    assert_eq!(
        replay.disposition,
        SandboxLifecycleCommandDisposition::AlreadyScheduled
    );
    assert_eq!(replay.sandbox, revived.sandbox);

    let foreign = caller("foreign-owner", [Capability::UseOwnSandboxes]);
    assert_eq!(
        service.pause(&foreign, &active.id).await,
        Err(SandboxLifecycleCommandError::NotFound)
    );
    assert_eq!(
        service.revive(&foreign, &paused.id).await,
        Err(SandboxLifecycleCommandError::NotFound)
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(scheduled.sandbox)
    );
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(revived.sandbox)
    );
}

#[tokio::test]
async fn lifecycle_authorization_happens_before_lookup_and_foreign_ids_are_hidden() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        profiles,
        SandboxPolicy::default(),
        Arc::new(crate::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let value = stored_sandbox();
    store.create_sandbox(value.clone()).await.unwrap();

    assert_eq!(
        service.pause(&caller("owner", []), &value.id).await,
        Err(SandboxLifecycleCommandError::Forbidden)
    );
    assert_eq!(
        service
            .pause(
                &caller("stranger", [Capability::UseOwnSandboxes]),
                &value.id,
            )
            .await,
        Err(SandboxLifecycleCommandError::NotFound)
    );
    assert_eq!(
        service
            .pause(
                &caller("stranger", [Capability::UseOwnSandboxes]),
                &crate::SandboxId("sbx_missing".into()),
            )
            .await,
        Err(SandboxLifecycleCommandError::NotFound)
    );
    assert_eq!(store.get_sandbox(&value.id).await.unwrap(), Some(value));
}

#[tokio::test]
async fn ineligible_lifecycle_states_have_route_specific_errors() {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        profiles,
        SandboxPolicy::default(),
        Arc::new(crate::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    let owner = caller("owner", [Capability::UseOwnSandboxes]);
    let mut retiring = stored_sandbox();
    retiring.status = SandboxStatus::Retiring;
    retiring
        .work
        .schedule(SandboxWorkStep::StopAgents, "2026-09-05T00:31:00Z".into());
    store.create_sandbox(retiring.clone()).await.unwrap();

    assert_eq!(
        service.pause(&owner, &retiring.id).await,
        Err(SandboxLifecycleCommandError::SandboxNotActive {
            status: SandboxStatus::Retiring,
        })
    );
    assert_eq!(
        service.revive(&owner, &retiring.id).await,
        Err(SandboxLifecycleCommandError::SandboxNotPaused {
            status: SandboxStatus::Retiring,
        })
    );
}

#[test]
fn lifecycle_command_errors_have_stable_rest_codes() {
    assert_eq!(SandboxLifecycleCommandError::Forbidden.code(), "forbidden");
    assert_eq!(
        SandboxLifecycleCommandError::NotFound.code(),
        "sandbox_not_found"
    );
    assert_eq!(
        SandboxLifecycleCommandError::SandboxNotActive {
            status: SandboxStatus::Retiring,
        }
        .code(),
        "sandbox_not_active"
    );
    assert_eq!(
        SandboxLifecycleCommandError::SandboxNotPaused {
            status: SandboxStatus::Active,
        }
        .code(),
        "sandbox_not_paused"
    );
    assert_eq!(
        SandboxLifecycleCommandError::Corrupt("bad".into()).code(),
        "stored_sandbox_corrupt"
    );
    assert_eq!(
        SandboxLifecycleCommandError::Unavailable("down".into()).code(),
        "sandbox_lifecycle_unavailable"
    );
}

fn caller(subject: &str, capabilities: impl IntoIterator<Item = Capability>) -> Caller {
    Caller::new(SubjectId(subject.into()), Authorization::new(capabilities))
}

fn stored_sandbox() -> Sandbox {
    let mut value = sandbox();
    value.id.0 = "sbx_owner_active".into();
    value.revision = 1;
    value
}

fn stored_paused_sandbox() -> Sandbox {
    let mut value = native();
    value.name = "owner-paused".into();
    value.revision = 1;
    value.status = SandboxStatus::Paused;
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value.lifecycle.home_recovery = value.lifecycle.select_home_recovery().unwrap();
    value.validate().unwrap();
    value
}

struct FixedSpend(crate::budget::PlatformAdmissionState);

#[async_trait::async_trait]
impl crate::budget::PlatformSpendLedger for FixedSpend {
    async fn admission_state(
        &self,
        _: u64,
    ) -> Result<crate::budget::PlatformAdmissionState, crate::budget::BudgetError> {
        Ok(self.0.clone())
    }

    async fn spend_state(
        &self,
        _: u64,
    ) -> Result<crate::budget::PlatformSpendState, crate::budget::BudgetError> {
        Err(crate::budget::BudgetError::Unavailable)
    }

    async fn record_cloud_observation(
        &self,
        _: crate::budget::CloudObservationInput,
        _: u64,
    ) -> Result<crate::budget::PlatformSpendState, crate::budget::ObservationError> {
        Err(crate::budget::ObservationError::Unavailable)
    }
}

fn closed(reason: crate::budget::ClosureReason) -> Arc<FixedSpend> {
    Arc::new(FixedSpend(crate::budget::PlatformAdmissionState {
        configured: true,
        operator_control: crate::budget::OperatorAdmissionState::Open,
        closures: vec![crate::budget::Closure {
            reason,
            since: 1,
            settings_revision: 1,
            committed_at_entry: 0,
        }],
    }))
}

async fn paused_service(
    spend: Arc<FixedSpend>,
) -> (Arc<SandboxService>, Arc<InMemorySandboxStore>, Sandbox) {
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxService::new(
        store.clone(),
        Arc::new(InMemoryProfileStore::default()),
        SandboxPolicy::default(),
        Arc::new(crate::sandbox::FixedSandboxCredentialPrerequisite::Ready),
    );
    service.attach_platform_spend(spend);
    let paused = stored_paused_sandbox();
    store.create_sandbox(paused.clone()).await.unwrap();
    (service, store, paused)
}

#[tokio::test]
async fn revive_is_refused_while_the_platform_is_closed_for_commitments() {
    use crate::budget::{BudgetError, ClosureReason};
    let owner = caller("owner", [Capability::UseOwnSandboxes]);
    for (reason, refusal) in [
        (ClosureReason::SpendStop, BudgetError::PlatformExhausted),
        (ClosureReason::MeteringUnavailable, BudgetError::Unavailable),
    ] {
        let (service, store, paused) = paused_service(closed(reason)).await;
        assert_eq!(
            service.revive(&owner, &paused.id).await.unwrap_err(),
            SandboxLifecycleCommandError::Budget(refusal)
        );
        assert_eq!(
            store.get_sandbox(&paused.id).await.unwrap().unwrap().status,
            SandboxStatus::Paused
        );
        assert_eq!(
            SandboxLifecycleCommandError::Budget(refusal).code(),
            refusal.code()
        );
    }
    let (service, _, paused) = paused_service(closed(ClosureReason::SpendWarning)).await;
    assert_eq!(
        service
            .revive(&owner, &paused.id)
            .await
            .unwrap()
            .sandbox
            .status,
        SandboxStatus::Reviving
    );
}

#[tokio::test]
async fn cancel_pause_and_approval_decisions_stay_available_under_spend_stop() {
    let (service, store, _) = paused_service(closed(crate::budget::ClosureReason::SpendStop)).await;
    let owner = caller("owner", [Capability::UseOwnSandboxes]);
    let active = stored_sandbox();
    store.create_sandbox(active.clone()).await.unwrap();
    let paused = service.pause(&owner, &active.id).await.unwrap();
    assert_eq!(
        paused.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(paused.sandbox.status, SandboxStatus::Pausing);
}
