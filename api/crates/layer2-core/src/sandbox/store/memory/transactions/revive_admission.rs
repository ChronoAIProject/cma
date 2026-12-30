use super::super::super::lifecycle_command_origin::{
    lifecycle_command_origin_matches, transfer_pause_command, LifecycleCommandOrigin,
};
use super::super::super::revive_authority::{
    fresh_revive, observed_revive_lease, revive_claim_lease, revive_generation,
};
use super::*;
use crate::sandbox::agent_io::{
    AdmissionReceipt, AdmittedAgentCommand, AgentCommand, AgentResponseStatus,
};
use crate::sandbox::SandboxRuntimeProvisionReservation;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, ProviderObjectVersion, QuiescenceTarget,
    RollbackCause,
};
use layer3_adapter::agent_sandbox::NativePoolClaim;

/// Stage the numbered authority with the admitted parent and immutable trigger receipt.
// formal: open — Bind the same candidate and its retained Home Claim to the authority read during rollback.
pub(in crate::sandbox::store::memory) fn stage_admission(
    candidate: &mut State,
    previous: &Sandbox,
    trigger: Option<AdmissionReceipt>,
) -> Result<(), SandboxStoreError> {
    let next = candidate
        .sandboxes
        .get_mut(&previous.id)
        .ok_or(SandboxStoreError::NotFound)?;
    if !fresh_revive(previous.status, next.status) {
        return Ok(());
    }
    if next.lifecycle.suspended_runtime.is_none() {
        candidate.revive_authority.remove(&previous.id);
        return Ok(());
    }
    let Some(claim) = retained_claim(next) else {
        candidate.revive_authority.remove(&previous.id);
        return Ok(());
    };
    let lease = revive_claim_lease(next.status, next.in_flight_operation())
        .ok_or(SandboxStoreError::Conflict)?;
    previous
        .validate_operation_successor(lease, MajorOpKind::ReviveSandbox)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let source_generation = next
        .retained_home_recovery()
        .ok_or(SandboxStoreError::Conflict)?
        .source_generation;
    let generation = revive_generation(
        previous.lifecycle.runtime_generation_high_water,
        source_generation,
        next.lifecycle.runtime_generation_high_water,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let context = OperationContext {
        sandbox_id: next.id.clone(),
        resource: OperationResource::Sandbox,
        lease: lease.clone(),
        owner_epoch: 0,
        runtime_generation: generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: next.id.to_string(),
            claim: Some(ProviderObjectVersion {
                uid: claim.uid.clone(),
                resource_version: claim.resource_version.clone(),
            }),
            controller: None,
        },
    };
    let reservation = SandboxRuntimeProvisionReservation {
        operation_id: lease.op_id.clone(),
        generation,
    };
    next.lifecycle.runtime_generation_high_water = generation;
    next.lifecycle.runtime_provision = Some(reservation);
    let id = next.id.clone();
    if let Some(trigger) = &trigger {
        super::super::command_revival::park_native_trigger(candidate, trigger)?;
    }
    if let Some(pause) = previous.operation_lease() {
        transfer_pause_commands(candidate, &id, pause, &context.lease)?;
    }
    candidate.revive_authority.insert(
        id,
        MemoryReviveAuthority {
            context,
            trigger,
            cause: None,
        },
    );
    Ok(())
}

/// Capture the actual command receipt while its native operation is still protected by the store lock.
// formal: open — Select the immutable Message receipt from the numbered authority of the locked parent.
pub(in crate::sandbox::store::memory) fn command_origin(
    state: &State,
    parent: &Sandbox,
    record: &AdmittedAgentCommand,
) -> Option<MemoryLifecycleCommandOrigin> {
    if record.status != AgentResponseStatus::Queued
        || !matches!(
            record.receipt.envelope.command,
            AgentCommand::Message { .. }
        )
    {
        return None;
    }
    retained_claim(parent)?;
    let lease = state
        .pause_authority
        .get(&parent.id)
        .and_then(|authority| authority.observed_lease(parent))
        .or_else(|| {
            state
                .revive_authority
                .get(&parent.id)
                .and_then(|authority| authority.observed_lease(parent))
        })?;
    Some(MemoryLifecycleCommandOrigin {
        sandbox_id: parent.id.clone(),
        receipt: record.receipt.clone(),
        operation_id: lease.op_id.clone(),
        originating_fence: lease.originating_fence(),
        kind: lease.op_kind,
    })
}

impl MemoryLifecycleCommandOrigin {
    // formal: no decision — Borrow the fields of the stored origin.
    fn coordinates(&self) -> LifecycleCommandOrigin<'_> {
        LifecycleCommandOrigin {
            sandbox: self.sandbox_id.as_str(),
            operation: self.operation_id.as_str(),
            fence: self.originating_fence,
            kind: self.kind,
        }
    }

    pub(in crate::sandbox::store::memory) fn matches(
        &self,
        sandbox: &SandboxId,
        lease: &ActiveOpLease,
    ) -> bool {
        lifecycle_command_origin_matches(self.coordinates(), sandbox.as_str(), lease)
    }
}

// formal: open — Transfer exactly the matching sidecars in the cloned candidate using transfer_pause_command.
fn transfer_pause_commands(
    candidate: &mut State,
    id: &SandboxId,
    pause: &ActiveOpLease,
    revive: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    for (id_key, origin) in &mut candidate.lifecycle_command_origins {
        if let Some(next) = transfer_pause_command(origin.coordinates(), id.as_str(), pause, revive)
        {
            let record = candidate
                .agent_commands
                .get(id_key)
                .ok_or(SandboxStoreError::Conflict)?;
            if record.receipt != origin.receipt
                || &record.receipt.envelope.command_id != id_key
                || !matches!(
                    record.status,
                    AgentResponseStatus::Queued | AgentResponseStatus::Cancelled
                )
                || record.work != Default::default()
            {
                return Err(SandboxStoreError::Conflict);
            }
            record
                .validate()
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            origin.operation_id = next.operation.to_owned();
            origin.originating_fence = next.fence;
            origin.kind = next.kind;
        }
    }
    Ok(())
}

// formal: data — Read the retained Home Claim through its existing accessor.
fn retained_claim(sandbox: &Sandbox) -> Option<&NativePoolClaim> {
    let home = sandbox.lifecycle.home.as_ref()?;
    home.receipt.as_ref()?;
    home.retained_native_claim()
}

impl MemoryReviveAuthority {
    /// Return the locked lease for the same admitted allocation, across takeover.
    // formal: open — Project the actual Sandbox status, lease, generation and retained Home Claim.
    pub(in crate::sandbox::store::memory) fn observed_lease<'a>(
        &self,
        sandbox: &'a Sandbox,
    ) -> Option<&'a ActiveOpLease> {
        observed_revive_lease(
            self.context.receiver_claim(),
            sandbox.id.as_str(),
            sandbox.status,
            sandbox.in_flight_operation(),
            sandbox.lifecycle.runtime_generation_high_water,
            retained_claim(sandbox)
                .map(|claim| (claim.uid.as_str(), claim.resource_version.as_str())),
        )
    }
}

impl InMemorySandboxStore {
    /// Read the pinned allocation and the current numbered Revive write lease.
    // formal: blocked — The mutex supplies the state row and admission; observed_revive_lease checks their exact lineage.
    pub fn numbered_revive_context(&self, id: &SandboxId) -> Option<OperationContext> {
        let state = self.lock();
        let sandbox = state.sandboxes.get(id)?;
        let authority = state.revive_authority.get(id)?;
        let mut context = authority.context.clone();
        context.lease = authority.observed_lease(sandbox)?.clone();
        Some(context)
    }

    /// Acquire the exact expired Revive row, preserving its admitted allocation and cause.
    // formal: open — Bind the whole expected Sandbox row to the observed claim before the locked lease swap.
    pub fn claim_expired_revive(
        &self,
        expected: &Sandbox,
        member: &str,
    ) -> Result<NumberedReviveClaim, SandboxStoreError> {
        use super::super::super::pause_authority::{
            advance_expired_pause_lease, install_numbered_claim_lease, lookup_pause_lease,
            PauseLeaseAdvance, PauseLeaseLookup,
        };

        if member.is_empty() {
            return Err(SandboxStoreError::InvalidTransaction(
                "expired operation claim has invalid custody",
            ));
        }
        let expected_lease = revive_claim_lease(expected.status, expected.operation_lease())
            .ok_or(SandboxStoreError::InvalidTransaction(
                "expected an in-flight Sandbox Revive",
            ))?;
        let mut state = self.lock();
        let state = &mut *state;
        let Some(current) = state.sandboxes.get_mut(&expected.id) else {
            return Ok(NumberedReviveClaim::Superseded);
        };
        let incumbent = match lookup_pause_lease(expected_lease, current.operation_lease()) {
            PauseLeaseLookup::Missing => return Ok(NumberedReviveClaim::Superseded),
            PauseLeaseLookup::StaleFence => return Ok(NumberedReviveClaim::StaleFence),
            PauseLeaseLookup::Current(lease) => lease,
        };
        if &*current != expected
            || state
                .revive_authority
                .get(&expected.id)
                .and_then(|authority| authority.observed_lease(current))
                .is_none()
        {
            return Ok(NumberedReviveClaim::Superseded);
        }
        let now_ms = store_clock_ms()?;
        let successor = match advance_expired_pause_lease(incumbent, member.to_owned(), now_ms) {
            PauseLeaseAdvance::StillLive => return Ok(NumberedReviveClaim::Superseded),
            PauseLeaseAdvance::CannotAdvance => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "expired operation lease cannot advance",
                ))
            }
            PauseLeaseAdvance::Install(lease) => lease,
        };
        let applied = install_numbered_claim_lease(&mut current.lifecycle.op_lease, successor);
        Ok(NumberedReviveClaim::Applied(applied))
    }

    /// Set the rollback phase and first cause on the current numbered Revive.
    // formal: open — The mutex and clock supply the current row and time; the marker rules require the exact lease and write both fields.
    pub fn mark_revive_fencing_rollback(
        &self,
        context: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        use super::super::super::pause_authority::{
            lookup_pause_lease, matches_pause_marker_claim, PauseLeaseLookup,
        };
        use super::super::super::pause_marker::{
            install_pause_marker, pause_stored_marker, PauseMarker,
        };

        let mut state = self.lock();
        let state = &mut *state;
        let Some(sandbox) = state.sandboxes.get_mut(&context.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        match lookup_pause_lease(&context.lease, sandbox.operation_lease()) {
            PauseLeaseLookup::Missing => return Ok(Confirmed::Superseded),
            PauseLeaseLookup::StaleFence => return Ok(Confirmed::StaleFence),
            PauseLeaseLookup::Current(_) => {}
        }
        let Some(authority) = state.revive_authority.get_mut(&context.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        let Some(lease) = authority.observed_lease(sandbox) else {
            return Ok(Confirmed::Superseded);
        };
        if !matches_pause_marker_claim(
            authority.context.receiver_claim(),
            lease,
            context.receiver_claim(),
        ) {
            return Ok(Confirmed::Superseded);
        }
        let now_ms = store_clock_ms()?;
        match pause_stored_marker(lease, now_ms, authority.cause, cause) {
            PauseMarker::Superseded => Ok(Confirmed::Superseded),
            PauseMarker::InvalidCause => Err(SandboxStoreError::Conflict),
            PauseMarker::CorruptCause => Err(SandboxStoreError::Corrupt(
                "Revive rollback cause is missing or invalid".into(),
            )),
            PauseMarker::Replay(cause) => Ok(Confirmed::Replayed(cause)),
            PauseMarker::Install(cause) => {
                let lease = sandbox
                    .lifecycle
                    .op_lease
                    .as_mut()
                    .ok_or(SandboxStoreError::Conflict)?;
                install_pause_marker(&mut lease.phase, &mut authority.cause, cause);
                Ok(Confirmed::Applied(cause))
            }
        }
    }
}

#[cfg(test)]
pub(in crate::sandbox::store::memory) mod tests;
