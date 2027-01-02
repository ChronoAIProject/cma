//! Prepared Create effects for the unified operation runner.

use super::*;
use crate::sandbox::credential::{CredentialError, CredentialMaterial};
use cma_operation_runner::fenced_timeout::{
    create_prepared::{PreparedCreatePort, execute_prepared},
    create_prepared_rules::{
        PreparedBinding, PreparedCredentialSettlement, PreparedParentRuntime,
        prepared_create_executes, prepared_credential_settlement, prepared_inspection_ready,
        prepared_issuance_disposition, prepared_parent_read, prepared_retry_delay_ms,
    },
};

// formal: no decision — Borrow all five fields of the legacy runtime binding without interpreting them.
pub(in crate::sandbox) fn prepared_binding(
    binding: &layer2_core::sandbox::RuntimeBinding,
) -> PreparedBinding<'_> {
    PreparedBinding {
        handle: &binding.runtime_id,
        image: &binding.runtime_version,
        boot: binding.boot_id.as_deref(),
        generation: binding.provision_generation,
        bound_at: &binding.bound_at,
    }
}

struct PreparedCreateEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    credentials: &'a ManagedSandboxCredentials,
    custody: &'a MongoSandboxCredentialStore,
    ctx: &'a OperationContext,
    timing: ProvisionTiming,
}

impl PreparedCreatePort for PreparedCreateEffects<'_> {
    type Parent = Sandbox;
    type Lineage = PreparedCreateLineage;
    type Inspection = RuntimeAdoptionRequest;
    type Material = CredentialMaterial;
    type IssuanceError = CredentialError;
    type Receipt = PreparedCreateReceipt;
    type Error = PhaseBError;

    // formal: blocked — Read the current parent and apply the exact Prepared read rule. | async Store | Separate absence from unavailability through prepared_parent_read. | sandbox::worker_tests::execution_tests::prepared_create_worker_stack_tests::prepared_engine_claim_guard_refuses_in_phase_b_on_two_mib_workers
    async fn parent(&self) -> Result<Sandbox, PhaseBError> {
        prepared_parent_read(
            self.store.read_executing_create(self.ctx).await,
            Duration::from_millis(prepared_retry_delay_ms(self.ctx.attempt)),
        )
    }

    // formal: blocked — Load owned preparation and return a retry for a Store error. | async Store | Reuse the original parent and error mapping. | sandbox::worker_tests::native_prepared_guard_tests::native_prepared_claim_guard_retains_exact_authority_and_workspace_proof
    async fn owned(&self, parent: &Sandbox) -> Result<Option<PreparedCreateLineage>, PhaseBError> {
        self.store
            .read_owned_prepared_create(parent)
            .await
            .map_err(|_| self.retry())
    }

    // formal: no decision — Return the existing constant error for missing preparation.
    fn missing_preparation(&self) -> PhaseBError {
        PhaseBError::Fatal
    }

    fn prepare_inspection(&self, parent: &Sandbox) -> Result<RuntimeAdoptionRequest, PhaseBError> {
        let binding = parent.runtime.as_ref().ok_or(PhaseBError::Fatal)?;
        let handle = RuntimeHandle::new(&binding.runtime_id);
        let spec = sandbox_spec(parent, &self.worker.config.deployment_id)
            .map_err(|error| provider_failure(self.ctx, error))?;
        Ok(
            RuntimeAdoptionRequest::new(self.ctx.runtime_generation, handle, spec)
                .with_expected_image(&binding.runtime_version),
        )
    }

    async fn inspect(
        &self,
        parent: &Sandbox,
        request: &RuntimeAdoptionRequest,
    ) -> Result<(), PhaseBError> {
        let observed = self
            .worker
            .dependencies
            .adapter
            .inspect_runtime(request)
            .await
            .map_err(|error| provider_failure(self.ctx, error))?
            .ok_or_else(|| self.retry())?;
        crate::sandbox::runtime_attachment::validate_bound_inspection(
            parent,
            self.ctx.runtime_generation,
            &observed,
        )
        .map_err(|error| provider_failure(self.ctx, error))?;
        if !prepared_inspection_ready(
            observed
                .status
                .as_ref()
                .map(|status| (status.installation_ready, status.restore_pending)),
        ) {
            return Err(PhaseBError::Fatal);
        }
        Ok(())
    }

    // formal: blocked — Execute the existing mint for this exact parent and operation. | async credential issuer | Forward the result unchanged. | sandbox::worker_tests::native_prepared_guard_tests::native_prepared_claim_guard_retains_exact_authority_and_workspace_proof
    async fn mint(&self, parent: &Sandbox) -> Result<CredentialMaterial, CredentialError> {
        issue_create_credential(self.credentials, self.custody, parent, self.ctx).await
    }

    async fn settle(
        &self,
        inspected: Result<(), PhaseBError>,
        material: Result<CredentialMaterial, CredentialError>,
    ) -> Result<CredentialMaterial, PhaseBError> {
        match prepared_credential_settlement(inspected, Ok(material)) {
            PreparedCredentialSettlement::Ready((), material) => Ok(material),
            PreparedCredentialSettlement::Refused(error) => Err(error),
            PreparedCredentialSettlement::NeedsRuling(inspected, error) => {
                let ruling = create_issuance_refusal(self.store, self.ctx, error).await;
                Err(prepared_issuance_disposition(inspected, ruling))
            }
        }
    }

    // formal: no decision — Borrow the runtime and copy its parent revision.
    fn runtime<'a>(&self, parent: &'a Sandbox) -> PreparedParentRuntime<'a> {
        PreparedParentRuntime {
            revision: parent.revision,
            runtime: parent.runtime.as_ref().map(prepared_binding),
        }
    }

    // formal: blocked — Render the checked Runner retry for this attempt. | cross-crate rule | Pass the original attempt to the retry boundary. | sandbox::worker::native_create::prepared_engine::tests::prepared_retry_uses_the_original_attempt
    fn retry(&self) -> PhaseBError {
        prepared_retry(self.ctx.attempt)
    }

    // formal: blocked — Forward the original parent and retained preparation reads. | cross-crate typed lineage | The same local boundary maps a mismatch to lost custody. | sandbox::worker_tests::execution_tests::prepared_create_worker_stack_tests::prepared_engine_refuses_changed_retained_lineage
    fn confirm_lineage(
        &self,
        parent: &Sandbox,
        current: &Sandbox,
        lineage: &PreparedCreateLineage,
        held: Option<PreparedCreateLineage>,
    ) -> Result<(), PhaseBError> {
        confirm_retained_lineage(parent, current, lineage, held.as_ref())
    }

    async fn prepare_resources(
        &self,
        current: Sandbox,
        lineage: PreparedCreateLineage,
        inspection: &RuntimeAdoptionRequest,
        material: CredentialMaterial,
    ) -> Result<PreparedCreateReceipt, PhaseBError> {
        let authority = material.authority.clone();
        let credential = super::super::initial_runtime::bootstrap_credential(&current, material)?;
        let request = crate::sandbox::native_prepared::prepared_create_request_engine(
            &current,
            &lineage.reserved,
            self.ctx,
            credential,
        )
        .map_err(|error| provider_failure(self.ctx, error))?;
        let identity = &request
            .provenance
            .as_ref()
            .ok_or(PhaseBError::Fatal)?
            .runtime;
        let handle = &inspection.handle;
        let resources = with_confirmed_sandbox_receiver(
            self.ctx,
            handle,
            identity,
            self.worker
                .dependencies
                .adapter
                .prepare_agent_resources(handle, &request),
        )
        .await
        .map_err(|_| self.retry())?
        .ok_or(PhaseBError::CustodyLost)?
        .map_err(|error| provider_failure(self.ctx, error))?;
        let branch = crate::sandbox::native_prepared::prepared_worktree_branch(current.id.as_str());
        crate::sandbox::native_prepared::verify_prepared_create_receipt_engine(
            &request, &resources, &branch,
        )
        .map_err(|_| PhaseBError::Fatal)?;
        Ok(PreparedCreateReceipt {
            parent: current,
            lineage,
            credential: authority,
            resources,
        })
    }

    // formal: blocked — Emit the prepared inspection and mint completion label. | timing port | The Runner calls this after the ordered join. | sandbox::agent_worker_tests::prepared_pair_tests::prepared_create_lost_provider_reply_takes_over_in_both_directions
    fn runtime_ready(&mut self) {
        self.timing.completed("prepared_runtime_ready");
    }

    // formal: blocked — Emit the verified Prepare completion label. | timing port | The Runner calls this only after the verified reply. | sandbox::agent_worker_tests::prepared_pair_tests::prepared_create_lost_provider_reply_takes_over_in_both_directions
    fn resources_confirmed(&mut self) {
        self.timing.completed("prepared_resources_confirmed");
    }
}

// formal: blocked — Apply the Runner delay to the supplied attempt. | cross-crate rule | Convert the checked millisecond delay to the existing RetryAfter duration. | sandbox::worker::native_create::prepared_engine::tests::prepared_retry_uses_the_original_attempt
fn prepared_retry(attempt: u32) -> PhaseBError {
    PhaseBError::RetryAfter(Duration::from_millis(prepared_retry_delay_ms(attempt)))
}

// formal: blocked — Compare both original parent and preparation reads. | cross-crate typed lineage | The checked Layer 2 comparison supplies the entire custody decision. | sandbox::worker_tests::execution_tests::prepared_create_worker_stack_tests::prepared_engine_refuses_changed_retained_lineage
pub(in crate::sandbox) fn confirm_retained_lineage(
    parent: &Sandbox,
    current: &Sandbox,
    lineage: &PreparedCreateLineage,
    held: Option<&PreparedCreateLineage>,
) -> Result<(), PhaseBError> {
    if !layer2_core::sandbox::prepared_forward_lineage_matches(
        parent,
        current,
        lineage.retained(),
        held.map(PreparedCreateLineage::retained),
    ) {
        return Err(PhaseBError::CustodyLost);
    }
    Ok(())
}

impl SandboxWorker {
    // formal: no decision — Read this worker's Prepared Create rollout option.
    pub(in crate::sandbox) fn prepared_create_engine_enabled(&self) -> bool {
        self.config.prepared_create_engine_enabled
    }

    pub(in crate::sandbox) async fn execute_prepared_create_engine(
        &self,
        store: &MongoSandboxStore,
        credentials: &ManagedSandboxCredentials,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<PreparedCreateReceipt, PhaseBError> {
        if !prepared_create_executes(ctx.lease.op_kind, ctx.lease.phase) {
            return Err(PhaseBError::CustodyLost);
        }
        let mut effects = PreparedCreateEffects {
            worker: self,
            store,
            credentials,
            custody,
            ctx,
            timing: ProvisionTiming::new(),
        };
        let effects = &mut effects;
        constructed(move || execute_prepared(effects)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepared_retry_uses_the_original_attempt() {
        for (attempt, ms) in [(0, 250), (1, 500), (2, 1_000), (3, 2_000), (u32::MAX, 2_000)] {
            assert!(matches!(
                prepared_retry(attempt),
                PhaseBError::RetryAfter(delay) if delay == Duration::from_millis(ms)
            ));
        }
    }
}
