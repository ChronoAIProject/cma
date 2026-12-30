use super::super::revive_terminal_rules::{
    revive_reservation_matches, revive_rollback_roster, RollbackAgent, RollbackRoster,
};
use super::*;
use crate::sandbox::agent_io::{
    AdmissionReceipt, AgentCommand, AgentResponseStatus, CommandFailureCode,
};
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::store::{prepare_retained_revive_rollback, MAX_SANDBOX_LIFECYCLE_AGENTS};
use crate::sandbox::RuntimeBinding;
use cma_operation_runner::fenced_timeout::{
    revive::ConfirmedReviveStop,
    revive_rules::{revive_rollback_claim, ReviveRollbackClaim},
    Confirmed, OperationContext, OperationResource, QuiescenceProof, QuiescenceTarget,
    RollbackCause,
};

#[derive(Clone)]
pub(in crate::sandbox::store) struct MemoryReviveRollback {
    context: OperationContext,
    cause: RollbackCause,
    source: RuntimeBinding,
    home_identity: String,
    stopped_generation: u64,
}

impl InMemorySandboxStore {
    /// Commit a provider-confirmed Revive rollback and its recorded wake outcome.
    // formal: open — Bind the locked parent, terminal receipt and command ledger to the current rollback claim.
    pub fn publish_retained_revive_rollback(
        &self,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        cause: RollbackCause,
        source: &RuntimeBinding,
        stopped: &ConfirmedReviveStop<layer3_adapter::RuntimeAdoptionRequest>,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || !matches!(ctx.quiescence_target, QuiescenceTarget::Allocation { .. })
            || !cause.applies_to(ctx)
            || !proof.matches(ctx)
        {
            return Ok(Confirmed::Superseded);
        }
        let Some(stopped) = stopped.target_for(ctx) else {
            return Ok(Confirmed::Superseded);
        };
        let home = stopped
            .spec
            .home_volume
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let home_identity = home
            .identity()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if stopped.spec.sandbox_id != ctx.sandbox_id.as_str()
            || stopped.handle.as_str() != source.runtime_id.as_str()
            || stopped.expected_image.as_deref() != Some(source.runtime_version.as_str())
        {
            return Ok(Confirmed::Superseded);
        }
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get(&ctx.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        let Some(lease) = current.operation_lease() else {
            return Ok(Confirmed::Superseded);
        };
        if lease.op_fence != ctx.lease.op_fence {
            return Ok(Confirmed::StaleFence);
        }
        if current.status == SandboxStatus::Paused
            && lease.renews(&ctx.lease)
            && state
                .revive_rollback_results
                .get(&current.id)
                .is_some_and(|receipt| {
                    receipt.cause == cause
                        && receipt.stopped_generation == stopped.generation
                        && receipt.home_identity == home_identity
                        && receipt.source == *source
                        && receipt.context.renews_receiver_operation(ctx)
                })
        {
            return Ok(Confirmed::Replayed(()));
        }

        let Some(authority) = state.revive_authority.get(&current.id) else {
            return Ok(Confirmed::Superseded);
        };
        let Some(lease) = authority.observed_lease(current) else {
            return Ok(Confirmed::Superseded);
        };
        let mut observed = authority.context.clone();
        observed.lease = lease.clone();
        if !revive_reservation_matches(
            &observed.lease.op_id,
            observed.runtime_generation,
            current
                .lifecycle
                .runtime_provision
                .as_ref()
                .map(|reservation| (reservation.operation_id.as_str(), reservation.generation)),
        ) {
            return Ok(Confirmed::Superseded);
        }
        if authority.cause != Some(cause)
            || !observed.renews_receiver_operation(ctx)
            || !revive_rollback_claim(ReviveRollbackClaim {
                resource: &observed.resource,
                claimed_sandbox: observed.sandbox_id.as_str(),
                observed_sandbox: current.id.as_str(),
                kind: lease.op_kind,
                phase: lease.phase,
                status: current.status,
                generation: observed.runtime_generation,
                high_water: current.lifecycle.runtime_generation_high_water,
                operation: &lease.op_id,
                restore: current
                    .lifecycle
                    .home_restore
                    .as_ref()
                    .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
            })
        {
            return Ok(Confirmed::Superseded);
        }

        let (failure_code, result_code) = match cause {
            RollbackCause::Deadline => (
                CommandFailureCode::SandboxReviveTimeout,
                "sandbox_revive_timeout",
            ),
            RollbackCause::EffectRefused => (
                CommandFailureCode::RuntimeUnavailable,
                "runtime_unavailable",
            ),
            RollbackCause::CreateCredentialExpiry => return Ok(Confirmed::Superseded),
        };
        let mut next = prepare_retained_revive_rollback(
            current,
            source.clone(),
            &home_identity,
            stopped.generation,
            observed.runtime_generation,
            at,
        )?;
        next.lifecycle.committed_revive_failure = Some((lease.op_fence, result_code));
        validate_revive_rollback_agents(&state, current)?;
        let mut candidate = state.clone();
        if let Some(trigger) = &authority.trigger {
            settle_revive_trigger(&mut candidate, current, trigger, failure_code, at)?;
        }
        save_record!(
            candidate,
            sandboxes,
            current.id.clone(),
            current.revision,
            next
        )?;
        append_sandbox_event(
            &mut candidate,
            &current.id,
            at.to_owned(),
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Reviving,
                to: SandboxStatus::Paused,
            },
        )?;
        candidate.revive_authority.remove(&current.id);
        candidate.revive_rollback_results.insert(
            current.id.clone(),
            MemoryReviveRollback {
                context: observed,
                cause,
                source: source.clone(),
                home_identity,
                stopped_generation: stopped.generation,
            },
        );
        if !super::lifecycle_execution::lifecycle_lease_is_current(lease.observe())? {
            return Ok(Confirmed::Superseded);
        }
        *state = candidate;
        Ok(Confirmed::Applied(()))
    }
}

// formal: core — Read current child rows in Agent ID order and execute the verified roster decision. | revive_terminal_rules::revive_rollback_roster
fn validate_revive_rollback_agents(
    state: &State,
    parent: &Sandbox,
) -> Result<(), SandboxStoreError> {
    let mut agents = state
        .agents
        .values()
        .filter(|agent| agent.sandbox_id == parent.id)
        .collect::<Vec<_>>();
    agents.sort_unstable_by(|left, right| left.id.cmp(&right.id));
    let observations = agents
        .into_iter()
        .map(|agent| RollbackAgent {
            status: agent.status,
            owner: agent.owner.as_str(),
            active_turn: agent.conversation.active_turn,
            has_turn_timeout: agent.conversation.turn_timeout.is_some(),
        })
        .collect::<Vec<_>>();
    match revive_rollback_roster(
        parent.owner.as_str(),
        &observations,
        MAX_SANDBOX_LIFECYCLE_AGENTS,
    ) {
        RollbackRoster::Eligible => Ok(()),
        RollbackRoster::Active | RollbackRoster::ForeignPaused(_) => {
            Err(SandboxStoreError::Conflict)
        }
        RollbackRoster::TooManyPaused(_) => Err(SandboxStoreError::Corrupt(
            "too many Agents for retained Revive".into(),
        )),
    }
}

// formal: open — Bind one ledger row and its cancellation evidence to the immutable admitted trigger receipt.
fn settle_revive_trigger(
    state: &mut State,
    sandbox: &Sandbox,
    trigger: &AdmissionReceipt,
    failure_code: CommandFailureCode,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let id = &trigger.envelope.command_id;
    let command = state
        .agent_commands
        .get(id)
        .ok_or(SandboxStoreError::Conflict)?;
    if command.receipt != *trigger
        || !matches!(trigger.envelope.command, AgentCommand::Message { .. })
    {
        return Err(SandboxStoreError::Conflict);
    }
    if command.status == AgentResponseStatus::Cancelled {
        let receipt = state
            .queued_cancellations
            .values()
            .find_map(|cancellation| {
                if cancellation.target.source_command_id != *id
                    || cancellation.target.expected_command_revision.checked_add(1)
                        != Some(command.revision)
                {
                    return None;
                }
                let record = state.agent_commands.get(&cancellation.command_id)?;
                (record.receipt.agent_order > command.receipt.agent_order)
                    .then_some((cancellation, record))
            });
        if let Some((cancellation, record)) = receipt {
            return cancellation
                .validate_response(record, command)
                .map_err(command_error);
        }
        return Err(SandboxStoreError::Conflict);
    }
    let agent = state
        .agents
        .get(&trigger.envelope.agent_id)
        .ok_or(SandboxStoreError::Conflict)?;
    if agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner {
        return Err(SandboxStoreError::Conflict);
    }
    let mut failed = command.clone();
    failed
        .reject_unclaimed(command.revision, failure_code, at.to_owned())
        .map_err(command_error)?;
    failed.validate().map_err(command_error)?;
    if let Some(lane) = state.agent_command_orders.get_mut(&agent.id) {
        if lane
            .lease
            .as_ref()
            .is_some_and(|lease| lease.claim.command_id == *id)
        {
            lane.lease = None;
        }
    }
    state.agent_commands.insert(id.clone(), failed);
    Ok(())
}

// formal: open — Map ledger corruption separately from failed write preconditions.
fn command_error(error: crate::sandbox::agent_io::CommandLedgerError) -> SandboxStoreError {
    use crate::sandbox::agent_io::CommandLedgerError;
    match error {
        CommandLedgerError::Corrupt => SandboxStoreError::Corrupt(error.to_string()),
        _ => SandboxStoreError::Conflict,
    }
}

#[cfg(test)]
mod tests;
