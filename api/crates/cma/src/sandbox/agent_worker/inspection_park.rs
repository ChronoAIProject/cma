//! Only the bound-runtime read can supply evidence for this disposition.
use super::super::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin};
use super::support::WorkerFailure;
use super::*;
use crate::store::agent_failure_pacing::ConnectionRetryObservation;
use layer2_core::agent_ownership::OwnershipToken;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind},
    RuntimeBinding, Sandbox,
};
use layer3_adapter::owner_protocol::{
    InspectionRefusal, OwnershipFailureReason, StagingInspectionRefusal,
};

pub(super) struct Inspection {
    claimed: Agent,
    lease: ActiveOpLease,
    binding: RuntimeBinding,
    refusal: InspectionRefusal,
}

tokio::task_local! {
    pub(super) static ATTEMPT: Option<Arc<OnceLock<Inspection>>>;
}

pub(super) async fn observe<F: Future>(
    agent: &Agent,
    sandbox: &Sandbox,
    lease: Option<&ActiveOpLease>,
    staging_expiry: Option<SystemTime>,
    read: F,
) -> F::Output {
    if let (Ok(Some(attempt)), Some(binding), Some(lease)) =
        (ATTEMPT.try_with(Clone::clone), &sandbox.runtime, lease)
    {
        let claimed = agent.clone();
        let lease = lease.clone();
        let binding = binding.clone();
        let staging_refusal = staging_expiry
            .map(|expiry| StagingInspectionRefusal::new(binding.runtime_id.clone(), expiry));
        return layer3_adapter::owner_protocol::observe_inspection_failure(
            move |refusal| {
                let _ = attempt.set(Inspection {
                    claimed: claimed.clone(),
                    lease: lease.clone(),
                    binding: binding.clone(),
                    refusal,
                });
            },
            staging_refusal,
            read,
        )
        .await;
    }
    read.await
}

pub(super) const INSPECTION_HANDOFF: &str = "agent_inspection_handoff_unconfirmed";

impl AgentWorker {
    pub(super) async fn confirm_inspection(
        &self,
        agent: &Agent,
        sandbox: &Sandbox,
        lease: &ActiveOpLease,
    ) -> Result<(), WorkerFailure> {
        if !self.dependencies.store.agent_inspection_parking_enabled() {
            return Ok(());
        }
        if let Some(binding) = &sandbox.runtime {
            self.dependencies
                .store
                .confirm_agent_inspection(agent, lease, binding)
                .await
                .map_err(|_| {
                    WorkerFailure::retryable(
                        INSPECTION_HANDOFF,
                        "inspection handoff could not be confirmed",
                    )
                })?;
        }
        Ok(())
    }

    pub(super) async fn park_failed_inspection(
        &self,
        attempt: &LifecycleAttempt,
        token: &OwnershipToken,
        observed: &OnceLock<Inspection>,
    ) -> Result<bool, LifecycleTaskFailure> {
        let Some(inspection) = observed.get() else {
            return Ok(false);
        };
        let refusal = &inspection.refusal;
        if !refused(refusal, token)
            || refusal.receiver.runtime_id() != inspection.binding.runtime_id
        {
            return Ok(false);
        }
        // StartAgent already has a bounded operation deadline; do not park it on
        // transient receiver deadline/transport blips during takeover or startup.
        if inspection.lease.op_kind == MajorOpKind::StartAgent
            && matches!(
                refusal.failure.reason,
                OwnershipFailureReason::Deadline | OwnershipFailureReason::TransportUnavailable
            )
        {
            return Ok(false);
        }
        self.dependencies
            .store
            .park_agent_inspection(
                token,
                &inspection.claimed,
                &inspection.lease,
                &inspection.binding,
                refusal.failure,
            )
            .await
            .map_err(|error| attempt.store(Origin::Execute, error))
    }
}

/// One retained recovery's admitted observation and its receiver's refusal. The
/// outermost run of the authority owns the slot because a refusal cancels the run.
#[derive(Default)]
pub(super) struct RetainedAttempt {
    admitted: OnceLock<ConnectionRetryObservation>,
    refusal: Arc<OnceLock<InspectionRefusal>>,
}

tokio::task_local! {
    pub(super) static RETAINED: Arc<RetainedAttempt>;
}

impl RetainedAttempt {
    pub(super) fn admit(
        &self,
        observed: ConnectionRetryObservation,
    ) -> &ConnectionRetryObservation {
        self.admitted.get_or_init(move || observed)
    }

    pub(super) fn admitted(&self) -> Option<&ConnectionRetryObservation> {
        self.admitted.get()
    }

    pub(super) fn observer(&self) -> impl Fn(InspectionRefusal) + Send + Sync + 'static {
        let refusal = self.refusal.clone();
        move |observed| {
            let _ = refusal.set(observed);
        }
    }
}

impl AgentWorker {
    /// Park a retained recovery whose bound receiver refused this exact owner.
    pub(super) async fn park_retained_refusal(
        &self,
        store: &crate::store::MongoSandboxStore,
        token: &OwnershipToken,
        attempt: &RetainedAttempt,
    ) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
        let (Some(retry), Some(refusal)) = (attempt.admitted.get(), attempt.refusal.get()) else {
            return Ok(false);
        };
        if !refused(refusal, token)
            || retry.inspected_runtime() != Some(refusal.receiver.runtime_id())
        {
            return Ok(false);
        }
        store
            .park_retained_inspection(retry, token, refusal.failure)
            .await
    }
}

/// The receiver refused this exact owner, not an older or foreign one.
fn refused(refusal: &InspectionRefusal, token: &OwnershipToken) -> bool {
    refusal.owner.agent_id == token.agent_id.as_str()
        && refusal.owner.instance_id == token.instance_id
        && refusal.owner.epoch == token.epoch
        && refusal.owner.protocol == token.protocol
}
