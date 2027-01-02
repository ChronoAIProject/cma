#[cfg(test)]
use std::time::SystemTime;

#[cfg(test)]
use layer2_core::rfc3339_at;
#[cfg(test)]
use layer2_core::sandbox::store::{
    SandboxLifecycleStore, SandboxStoreError, SandboxTransaction, SandboxTransactionError,
    SandboxTransactionOutcome,
};
use layer2_core::sandbox::work_retry::WorkRetryFailure;
#[cfg(test)]
use layer2_core::sandbox::{
    Sandbox, SandboxEventKind, SandboxStatus, SandboxWorkState, TypedFailure,
};
#[cfg(test)]
use layer3_adapter::RuntimeHandle;

use super::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
#[cfg(test)]
use super::{SandboxDependencyError, SandboxWorker};
use crate::sandbox::credential::{CredentialError, CredentialMaterial};
use crate::sandbox::funding::FundingError;
mod adapter_failure;
mod credential_policy;
pub(super) use adapter_failure::adapter_failure;
pub(super) use credential_policy::{
    credential_rotation_at, credential_valid_for_delivery, material_matches,
};

#[cfg(test)]
impl SandboxWorker {
    pub(super) async fn handle_failure(
        &self,
        mut sandbox: Sandbox,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if failure.is_stale_fence() {
            return Err(SandboxStoreError::Conflict);
        }
        if sandbox.status == SandboxStatus::Retiring || failure.retryable {
            return self.retry_failure(sandbox, failure, now).await;
        }
        let expected_revision = sandbox.revision;
        self.claimed_fence(&sandbox)?;
        let event_at = rfc3339_at(now);
        let work = &sandbox.work;
        sandbox.work = SandboxWorkState {
            authority_protocol: work.authority_protocol,
            execution: work.execution,
            prepared_installation_digest: work.prepared_installation_digest.clone(),
            retirement_credential_recovery: work.retirement_credential_recovery,
            next_fence: work.next_fence,
            ..SandboxWorkState::settled(event_at.clone())
        };
        let typed = failure.typed();
        sandbox
            .transition(SandboxStatus::Failed, event_at.clone(), Some(typed.clone()))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        commit_advance(
            &self.dependencies.store,
            expected_revision,
            sandbox,
            event_at,
            SandboxEventKind::Failed { failure: typed },
        )
        .await?;
        Ok(())
    }

    pub(super) async fn retry_failure(
        &self,
        mut sandbox: Sandbox,
        failure: WorkerFailure,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if failure.is_stale_fence() {
            return Err(SandboxStoreError::Conflict);
        }
        let decision = self.retry_decision(&sandbox, &failure, self.config.retry_delay);
        let telemetry = self.retry_telemetry(&sandbox, &failure, decision, now);
        let native_retry = self.native_retry_class(&sandbox, &failure);
        let expected_revision = sandbox.revision;
        let fence = self.claimed_fence(&sandbox)?;
        let event_at = rfc3339_at(now);
        sandbox
            .work
            .retry(&self.config.holder, fence, rfc3339_at(now + decision.delay))
            .map_err(|_| SandboxStoreError::Conflict)?;
        sandbox.revision = expected_revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        sandbox.updated_at = event_at.clone();
        self.dependencies
            .store
            .save_sandbox(expected_revision, sandbox)
            .await?;
        cma_operation_runner::fenced_timeout::native_retry_published(native_retry);
        if let Some(telemetry) = telemetry {
            telemetry.published();
        }
        Ok(())
    }

    fn claimed_fence(&self, sandbox: &Sandbox) -> Result<u64, SandboxStoreError> {
        sandbox
            .work
            .lease
            .as_ref()
            .filter(|lease| lease.holder == self.config.holder)
            .map(|lease| lease.fence)
            .ok_or(SandboxStoreError::Conflict)
    }
}

#[cfg(test)]
async fn commit_advance(
    store: &std::sync::Arc<dyn SandboxLifecycleStore>,
    expected_revision: u64,
    sandbox: Sandbox,
    event_at: String,
    event: SandboxEventKind,
) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("advanced sandbox is invalid: {error}"))
    })?;
    store
        .commit_with_outcome(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision,
            sandbox: Box::new(sandbox),
            event_at,
            event,
        })
        .await
}

#[cfg(test)]
pub(super) fn runtime(sandbox: &Sandbox) -> Option<RuntimeHandle> {
    sandbox
        .runtime
        .as_ref()
        .map(|binding| RuntimeHandle(binding.runtime_id.clone()))
}

#[derive(Debug, Clone)]
pub(super) struct WorkerFailure {
    class: &'static str,
    detail: String,
    retryable: bool,
    retry_kind: WorkRetryFailure,
    pub(super) native_claim_pending: bool,
    pub(super) startup_hold: bool,
}

impl WorkerFailure {
    pub(super) fn retryable(detail: &str) -> Self {
        Self::new("retryable_transient", detail, true)
    }

    pub(super) fn waiting(detail: &str) -> Self {
        Self::retryable(detail).with_retry_kind(WorkRetryFailure::Waiting)
    }

    pub(super) fn with_retry_kind(mut self, kind: WorkRetryFailure) -> Self {
        self.retry_kind = kind;
        self
    }

    #[cfg(test)]
    pub(super) fn retry_kind(&self) -> WorkRetryFailure {
        self.retry_kind
    }

    fn resource_quota(detail: &str) -> Self {
        Self::new("resource_quota", detail, false)
    }

    pub(super) fn terminal_validation(detail: &str) -> Self {
        Self::new("terminal_validation", detail, false)
    }

    pub(super) fn terminal_security(detail: &str) -> Self {
        Self::new("terminal_security", detail, false)
    }

    fn service_not_granted(service: &str) -> Self {
        Self::new("service_not_granted", service, false)
    }

    pub(super) fn new(class: &'static str, detail: &str, retryable: bool) -> Self {
        Self {
            class,
            detail: safe_detail(detail),
            retryable,
            native_claim_pending: false,
            startup_hold: false,
            retry_kind: if retryable {
                WorkRetryFailure::Transient
            } else {
                WorkRetryFailure::ExternalAction
            },
        }
    }

    pub(super) fn is_retryable(&self) -> bool {
        self.retryable
    }

    #[cfg(test)]
    pub(super) fn is_stale_fence(&self) -> bool {
        self.class == "stale_fence"
    }

    #[cfg(test)]
    pub(super) fn detail(&self) -> &str {
        &self.detail
    }

    #[cfg(test)]
    pub(super) fn typed(&self) -> TypedFailure {
        TypedFailure {
            class: self.class.into(),
            detail: self.detail.clone(),
        }
    }
}

pub(super) fn credential_failure(error: CredentialError) -> WorkerFailure {
    match error {
        CredentialError::WaitingForAccess => WorkerFailure::waiting("waiting for personal access"),
        CredentialError::MissingConsent { .. } => {
            WorkerFailure::new("service_not_allowed", "A service needs consent", false)
        }
        CredentialError::RenewalApprovalRequired => WorkerFailure::new(
            "credential_renewal_approval_required",
            "Sandbox service access needs owner approval",
            false,
        ),
        CredentialError::OwnerReauthorization { .. } => WorkerFailure::new(
            "owner_reauthorization_required",
            "verified owner reauthorization is required",
            false,
        ),
        CredentialError::RetirementAuthorityReplaced(_) => {
            WorkerFailure::waiting("retirement authority changed")
        }
        CredentialError::Uncertain => {
            WorkerFailure::waiting("credential issuance is uncertain; reconciliation will retry")
        }
        CredentialError::ServiceNotGranted(service) => {
            WorkerFailure::service_not_granted(service.as_str())
        }
        CredentialError::Unavailable(_) | CredentialError::RenewalAuthorityUnavailable => {
            WorkerFailure::retryable("credential dependency unavailable")
        }
        CredentialError::Security(_) => {
            WorkerFailure::terminal_security("credential authority was refused")
        }
    }
}

/// The Create's one credential dispatch.
pub(super) async fn issue_create_credential(
    credentials: &crate::sandbox::credential::ManagedSandboxCredentials,
    custody: &crate::store::MongoSandboxCredentialStore,
    parent: &layer2_core::sandbox::Sandbox,
    ctx: &OperationContext,
) -> Result<CredentialMaterial, CredentialError> {
    credentials
        .issue_for_create(custody, parent, ctx, std::time::SystemTime::now())
        .await
}

/// Settles the Create's credential against the step that ran beside it. An
/// attempt that lost custody there rules on nothing. With custody, a refused
/// credential ends the Create whatever else that step reports.
pub(crate) async fn settle_create_credential<T>(
    store: &crate::store::MongoSandboxStore,
    ctx: &OperationContext,
    beside: Result<T, PhaseBError>,
    material: Result<Result<CredentialMaterial, CredentialError>, PhaseBError>,
) -> Result<(T, CredentialMaterial), PhaseBError> {
    let error = match material {
        Ok(Ok(material)) => return Ok((beside?, material)),
        Ok(Err(error)) => error,
        Err(failure) => {
            beside?;
            return Err(failure);
        }
    };
    if matches!(beside, Err(PhaseBError::CustodyLost)) {
        return Err(PhaseBError::CustodyLost);
    }
    match create_issuance_refusal(store, ctx, error).await {
        failure @ (PhaseBError::Fatal | PhaseBError::CustodyLost) => Err(failure),
        refusal => Err(beside.err().unwrap_or(refusal)),
    }
}

// formal: blocked — Await the receipt before returning a terminal Revive refusal. | async, MongoDB | Decided by access_gap::key_access. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_access_tests::missing_consent_retries_a_failed_write_and_never_overrides_a_lost_claim
pub(in crate::sandbox) async fn settle_revive_credential(
    store: &crate::store::MongoSandboxStore,
    ctx: &OperationContext,
    result: Result<CredentialMaterial, CredentialError>,
) -> Result<CredentialMaterial, PhaseBError> {
    use cma_auth::access_gap::{key_access, KeyAction, KeyObservation, ReviveFailure};
    let error = match result {
        Ok(material) => return Ok(material),
        Err(error) => error,
    };
    let (failure, guidance) = match &error {
        CredentialError::WaitingForAccess => (ReviveFailure::Waiting, None),
        CredentialError::MissingConsent {
            services,
            consent_url,
        } => (
            ReviveFailure::Missing,
            Some((services.as_slice(), consent_url.as_deref())),
        ),
        CredentialError::Uncertain => (ReviveFailure::Uncertain, None),
        CredentialError::Unavailable(_) => (ReviveFailure::Unavailable, None),
        _ => (ReviveFailure::Other, None),
    };
    let mut action = key_access(KeyObservation::Revive {
        failure,
        write: None,
    });
    if action == KeyAction::Note {
        let write = store.note_key_access(ctx, guidance).await.ok();
        action = key_access(KeyObservation::Revive {
            failure,
            write: Some(write),
        });
    }
    Err(match action {
        KeyAction::LostClaim => PhaseBError::CustodyLost,
        KeyAction::RetryAfter(seconds) => {
            PhaseBError::RetryAfter(std::time::Duration::from_secs(seconds))
        }
        KeyAction::Fatal => PhaseBError::Fatal,
        _ => PhaseBError::RetryAfter(std::time::Duration::from_secs(1)),
    })
}

/// This attempt's issuance call has returned, so no attempt still holds the
/// Create's one credential dispatch. For an uncertain result the store rules in
/// one transaction: a dispatch reserved without a result ends the Create now,
/// and an accepted result keeps it Executing for the next attempt to replay.
/// Every other failure keeps its own class.
pub(crate) async fn create_issuance_refusal(
    store: &crate::store::MongoSandboxStore,
    ctx: &OperationContext,
    error: CredentialError,
) -> PhaseBError {
    if error == CredentialError::WaitingForAccess {
        return match store.note_key_access(ctx, None).await {
            Ok(false) => PhaseBError::CustodyLost,
            _ => super::native_create::retry(ctx),
        };
    }
    if error == CredentialError::Uncertain {
        let phases = store.sandbox_phases("provisioning");
        // Boxed: this rare ruling must not widen every Create's Phase B future.
        let ruling = Box::pin(
            phases.mark_lost_create_issuance_rollback(ctx, crate::store::LostIssuance::Settled),
        )
        .await;
        if matches!(ruling, Ok(Confirmed::Applied(_) | Confirmed::Replayed(_))) {
            return PhaseBError::Fatal;
        }
    }
    if credential_failure(error).is_retryable() {
        super::native_create::retry(ctx)
    } else {
        PhaseBError::Fatal
    }
}

#[cfg(test)]
pub(super) fn dependency_failure(error: SandboxDependencyError) -> WorkerFailure {
    match error {
        SandboxDependencyError::AgentsStopping => {
            WorkerFailure::waiting(super::AGENTS_STOPPING_DETAIL)
        }
        SandboxDependencyError::Transient(detail) => WorkerFailure::retryable(
            "lifecycle dependency unavailable",
        )
        .with_retry_kind(if detail == "sandbox agents are still stopping" {
            WorkRetryFailure::Waiting
        } else {
            WorkRetryFailure::Transient
        }),
        SandboxDependencyError::ResourceQuota(_) => {
            WorkerFailure::resource_quota("lifecycle dependency has no available capacity")
        }
        SandboxDependencyError::Validation(_) => {
            WorkerFailure::terminal_validation("lifecycle dependency rejected the operation")
        }
        SandboxDependencyError::Security(_) => {
            WorkerFailure::terminal_security("lifecycle dependency refused its authority")
        }
    }
}

pub(super) fn funding_failure(error: FundingError) -> WorkerFailure {
    match error {
        FundingError::Conflict | FundingError::NotFound | FundingError::RateLimited(_) => {
            WorkerFailure::retryable("prepaid funding recovery is pending")
        }
        FundingError::Retryable(detail) => {
            WorkerFailure::retryable(&format!("prepaid Sandbox funding unavailable: {detail}"))
        }
        FundingError::NotEnrolled => WorkerFailure::resource_quota(
            "paid admission closed; existing funding must finish recovery and settlement",
        ),
        FundingError::Unfunded(detail) => WorkerFailure::resource_quota(&format!(
            "prepaid Sandbox window was not funded: {detail}"
        )),
        FundingError::Invalid(detail) => WorkerFailure::terminal_security(&format!(
            "prepaid Sandbox funding contract invalid: {detail}"
        )),
    }
}

fn safe_detail(detail: &str) -> String {
    let filtered = detail
        .chars()
        .filter(|character| !character.is_control())
        .take(256)
        .collect::<String>();
    if filtered.trim().is_empty() {
        "lifecycle operation failed".into()
    } else {
        filtered
    }
}

#[cfg(test)]
mod claim_guard_tests;
