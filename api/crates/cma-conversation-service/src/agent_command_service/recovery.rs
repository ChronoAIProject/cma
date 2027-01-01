use super::{
    admission_rules::{
        changed_observation, changed_target, conflict_recovery, recovered_receipt,
        recovers_receipt, refresh_decision, Observation, Recovery, RefreshRefusal,
    },
    record::{authority, owner, policy, source_kind},
    *,
};
use crate::agent_command_worker::work_state;

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;

// formal: core — Say whether a conflict may be answered with an earlier receipt. | In-memory request | Read the pinned policy, the binding, the interface and the command. | agent_command_service::admission_rules::recovers_receipt
pub(super) fn can_recover_terminal(
    source: CommandSubmissionSource,
    binding_policy: Option<Option<u64>>,
    expected: &CommandReservation,
) -> bool {
    recovers_receipt(
        binding_policy,
        binding_revision(expected.binding.as_ref()),
        interface(source_kind(source)),
        work(&expected.envelope.command),
    )
}

// formal: no decision — Borrow the values that a refreshed command must keep.
fn observation<'a>(scope: &'a str, request: &'a CommandReservation) -> Observation<'a> {
    Observation {
        scope,
        owner: owner(&request.envelope.owner),
        authority: authority(&request.envelope.authorization),
        policy: policy(&request.policy),
    }
}

// formal: no decision — Name each refusal for the log.
fn refusal_name(refusal: RefreshRefusal) -> &'static str {
    match refusal {
        RefreshRefusal::Scope => "scope",
        RefreshRefusal::Authorization => "authorization",
        RefreshRefusal::Policy => "policy",
        RefreshRefusal::Target => "target",
    }
}

impl AgentCommandService {
    // formal: core — Carry a command over to a fresh observation. | Records of Sandbox Domain | The target is compared only when the scope, the authority and the policy are the same. The command keeps its identity, its queue end and its first deadline. Also decided by agent_command_service::admission_rules::changed_observation, agent_command_service::admission_rules::changed_target, agent_command_service::caller_rules::first_end. | agent_command_service::admission_rules::refresh_decision
    pub(super) async fn prepare_refresh(
        &self,
        expected: &CommandReservation,
        refresh: RevisionRefresh,
        previous: &AuthorizedResource,
        fresh: (&AuthorizedResource, &mut CommandReservation),
        retry_deadline: tokio::time::Instant,
    ) -> Result<RefreshDecision, CommandAdmissionError> {
        let (fresh_authorized, fresh) = fresh;
        let mut target_mismatches = Vec::new();
        let refusal = match changed_observation(
            observation(&expected.scope(), expected),
            observation(&fresh.scope(), fresh),
        ) {
            None => {
                target_mismatches = refresh.target_mismatches(previous, fresh_authorized, fresh);
                changed_target(target_mismatches.len())
            }
            refusal => refusal,
        };
        let decision = refresh_decision(refusal, binding_revision(fresh.binding.as_ref()));
        let refusal = refusal.map(refusal_name);
        tracing::info!(
            agent_hash = %expected.admission_agent_hash(),
            reason = refresh.code(),
            ?refusal,
            ?target_mismatches,
            expected_agent_revision = expected.expected_agent_revision,
            observed_agent_revision = fresh.expected_agent_revision,
            expected_sandbox_revision = expected.parent.expected_revision,
            observed_sandbox_revision = fresh.parent.expected_revision,
            refresh = match decision {
                RefreshDecision::Retry => "retry",
                RefreshDecision::RecoverTerminal => "lookup",
                RefreshDecision::Conflict => "refused",
            },
            "Command admission refresh evaluated"
        );
        if decision != RefreshDecision::Retry {
            return Ok(decision);
        }
        fresh.envelope.clone_from(&expected.envelope);
        fresh.key_sha256.clone_from(&expected.key_sha256);
        fresh.response_id = expected.response_id.clone();
        fresh.admitted_at = expected.admitted_at.clone();
        fresh.queue_deadline = expected.queue_deadline.clone();
        // Fresh evidence cannot extend the original authority or IO budget.
        fresh.authority_deadline = earlier(fresh.authority_deadline, Some(retry_deadline));
        fresh.validate()?;
        Ok(decision)
    }

    /// A reservation conflict may precede the key check. A lost commit reply
    /// may already have an accepted receipt of any status.
    // formal: core — Answer a conflict with the receipt of the same command. | ResourceAccessService and AgentCommandStore | A late or unavailable read keeps the first answer. The authority is checked again after the read. Also decided by agent_command_service::admission_rules::conflict_recovery. | agent_command_service::admission_rules::recovered_receipt
    pub(super) async fn recover_terminal_on_conflict(
        &self,
        authorized: &AuthorizedResource,
        target: &ResourceTarget,
        expected: &CommandReservation,
        retry_deadline: tokio::time::Instant,
        result: Result<CommandReservationResult, CommandLedgerError>,
    ) -> Result<Result<CommandReservationResult, CommandLedgerError>, CommandAdmissionError> {
        let recovery = conflict_recovery(store_end(&result));
        if recovery == Recovery::Keep {
            return Ok(result);
        }
        expected.require_current_authority()?;
        let capability = command_capability(&expected.envelope.command);
        let read = match tokio::time::timeout_at(
            retry_deadline,
            self.read_admitted(authorized, target, capability, expected),
        )
        .await
        {
            Ok(outcome) => outcome,
            Err(_) => {
                expected.require_current_authority()?;
                return Ok(result);
            }
        };
        match read {
            Ok(Some(record)) if recovered_receipt(recovery, work_state(record.status)) => {
                expected.require_current_authority()?;
                Ok(Ok(CommandReservationResult::Existing(Box::new(record))))
            }
            Ok(_) | Err(CommandAdmissionError::Ledger(CommandLedgerError::Unavailable)) => {
                Ok(result)
            }
            Err(error) => Err(error),
        }
    }
}
