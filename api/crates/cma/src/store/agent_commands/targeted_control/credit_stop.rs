use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER;
use cma_core_store::credit_standing::owner_pause::interrupt_reservation::{
    credit_interrupt_apply_effect, credit_interrupt_personal_policy,
    credit_interrupt_reservation_step, credit_interrupt_saved_target_matches,
    credit_interrupt_source_count, credit_interrupt_source_matches, CreditInterruptApplyEffect,
    CreditInterruptApplyResult, CreditInterruptAttempt, CreditInterruptReservationStep,
    CreditInterruptSourceCount,
};
use cma_core_store::credit_standing::owner_pause::stop_commit::{
    credit_interrupt_admission_effect, credit_interrupt_body_error, credit_stop_commit_effect,
    CreditInterruptAdmissionEffect, CreditInterruptBodyError, CreditInterruptBodyFailure,
    CreditStopCommitEffect, CreditStopWrite,
};
use cma_core_store::credit_standing::owner_pause::{
    credit_interrupt_retryable, CreditInterruptProgress as InterruptOutcome,
    CreditInterruptRejection, CreditInterruptStatus, OwnerPauseCause,
};
use cma_core_store::credit_standing::{CreditStopAction, CreditStopTarget};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::{
    command_key_digest, AdmittedAgentCommand, AgentAuthorizationRevision, AgentCommand,
    AgentCommandEnvelope, AgentCommandPolicy, AgentCommandSource, AgentResponseStatus,
    AgentSourceKind, CommandFailureCode, CommandLedgerError, CommandReservation,
    TargetedControlInspection, TargetedControlReservation, TargetedResponse,
    AGENT_IO_SCHEMA_VERSION, MAX_COMMAND_QUEUE_CAPACITY,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxMutationGuard, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use crate::store::credit_stop::{
    credit_commit, matches_active_interrupt, matches_active_target, CreditInterruptProgress,
    CreditInterruptReceipt, CreditPauseAuthority,
};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, MongoSandboxStore,
};
use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};

use super::super::{read_control_resources, records, ApplyError};
use super::{apply, checked_cancel, Mode};

mod authority;
pub(in crate::store::agent_commands) use authority::retained_credit_stop;

const CREDIT_ACTOR: &str = "cma-credit-stop";

pub(super) struct StopFence<'a> {
    authority: CreditPauseAuthority<'a>,
    target: &'a CreditStopTarget,
    attempt: u64,
}

impl StopFence<'_> {
    // formal: no decision — Encode the exact reservation inputs alongside the existing targeted binding.
    pub(super) fn retained(self, policy: &ResourcePolicyFence) -> Result<Document, ApplyError> {
        let OwnerPauseCause::CreditStop(episode) = self.authority.cause;
        let (payer, service, episode) = episode.key();
        let signed = |value| i64::try_from(value).map_err(|_| CommandLedgerError::Invalid);
        let mut row = doc! {
            "payer": payer,
            "service": service,
            "episode": signed(episode)?,
            "sandbox": self.target.sandbox.as_str(),
            "sandbox_created_at": &self.target.sandbox_created_at,
            "sandbox_runtime_generation": signed(self.target.runtime_generation)?,
            "policy_revision": signed(policy.policy_revision)?,
        };
        if self.attempt > 0 {
            row.insert("attempt", signed(self.attempt)?);
        }
        Ok(row)
    }

    // formal: blocked — Fence the exact payer on the targeted control's admission transaction. | async standing port | Reuse the fresh observation and its conditional standing write before reservation. | credit_adapter_does_not_fence_a_stop_after_a_newer_yes_commits
    pub(super) async fn fence(
        &self,
        store: &MongoSandboxStore,
        parent: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<bool, ApplyError> {
        let Some(standing) = store.credit_standing() else {
            return Ok(false);
        };
        let now = u64::try_from(mongodb::bson::DateTime::now().timestamp_millis())
            .map_err(mongodb::error::Error::custom)?;
        Ok(standing
            .fence_credit_stop_in_session(
                session,
                &parent.owner,
                self.authority.observation,
                self.target,
                now,
            )
            .await?)
    }
}

impl MongoSandboxStore {
    // formal: blocked — Reserve or recover the exact credit-owned Interrupt. | MongoDB driver | Use credit_interrupt_body_error, credit_interrupt_admission_effect and credit_stop_commit_effect on the guarded session. | credit_interrupt_successor_reaches_pause_after_the_exact_cutoff
    pub(crate) async fn reserve_credit_interrupt(
        &self,
        target: &CreditStopTarget,
        authority: CreditPauseAuthority<'_>,
    ) -> Result<CreditInterruptProgress, SandboxStoreError> {
        use crate::store::mongo_request_unavailable;
        use InterruptOutcome::{Pending, TargetChanged};

        let mut session = self
            .client
            .start_session()
            .await
            .map_err(mongo_request_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(mongo_request_unavailable)?;
        let mut session = GuardedSession::new(session, true);
        let staged = stage_interrupt(self, &mut session, target, authority).await;
        let (progress, created) = match staged {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                let failure = match &error {
                    ApplyError::Domain(CommandLedgerError::NotFound) => {
                        CreditInterruptBodyFailure::NotFound
                    }
                    ApplyError::Domain(CommandLedgerError::StaleClaim) => {
                        CreditInterruptBodyFailure::StaleClaim
                    }
                    ApplyError::Domain(CommandLedgerError::NotAdmissible) => {
                        CreditInterruptBodyFailure::NotAdmissible
                    }
                    ApplyError::Domain(CommandLedgerError::Conflict) => {
                        CreditInterruptBodyFailure::Conflict
                    }
                    ApplyError::Domain(CommandLedgerError::ControlBusy) => {
                        CreditInterruptBodyFailure::ControlBusy
                    }
                    ApplyError::Domain(CommandLedgerError::QueueFull) => {
                        CreditInterruptBodyFailure::QueueFull
                    }
                    ApplyError::Driver(error) => CreditInterruptBodyFailure::Driver {
                        confirmed_retry: is_confirmed_body_retry(error),
                    },
                    ApplyError::Domain(_) => CreditInterruptBodyFailure::OtherDomain,
                };
                return match credit_interrupt_body_error(failure) {
                    CreditInterruptBodyError::Changed => Ok(TargetChanged),
                    CreditInterruptBodyError::Busy => Ok(Pending),
                    CreditInterruptBodyError::Unavailable => match error {
                        ApplyError::Domain(error) => {
                            Err(crate::store::agent_commands::binding::domain_error(error))
                        }
                        ApplyError::Driver(error) => Err(mongo_request_unavailable(error)),
                    },
                };
            }
        };
        if credit_interrupt_admission_effect(created, matches!(progress, Pending))
            == CreditInterruptAdmissionEffect::Retain
        {
            session
                .abort_guarded()
                .await
                .map_err(mongo_request_unavailable)?;
            session.disarm();
            return Ok(progress);
        }
        let mut session = session.disarm();
        let commit = credit_commit(commit_transaction(&mut session).await);
        match credit_stop_commit_effect(CreditStopWrite::Interrupt, commit) {
            CreditStopCommitEffect::Notify => {
                self.notify_agent_command_admitted_for_sandbox(&target.sandbox);
                Ok(Pending)
            }
            CreditStopCommitEffect::Pending | CreditStopCommitEffect::ConfirmPause(_) => {
                Ok(Pending)
            }
            CreditStopCommitEffect::Unavailable(error) => Err(mongo_request_unavailable(error)),
        }
    }
}

// formal: blocked — Inspect the exact original credit control before authorizing a fresh reservation. | MongoDB driver | Apply credit_interrupt_reservation_step and validate the source read on the original targeted-control admission session. | credit_interrupt_successor_reaches_pause_after_the_exact_cutoff
async fn stage_interrupt(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    target: &CreditStopTarget,
    authority: CreditPauseAuthority<'_>,
) -> Result<(CreditInterruptProgress, bool), ApplyError> {
    use InterruptOutcome::{Pending, Settled, StandingUnconfirmed, TargetChanged};

    let CreditStopAction::Interrupt {
        agent: agent_id,
        agent_created_at,
        agent_runtime_generation,
        turn,
    } = &target.action
    else {
        return Ok((TargetChanged, false));
    };
    let OwnerPauseCause::CreditStop(episode) = authority.cause;
    let (payer, _, _) = episode.key();
    let (_, agent, parent, policy, _) =
        read_control_resources(store, agent_id, None, session, false).await?;
    if !matches_active_target(payer, target, &parent) {
        return Ok((TargetChanged, false));
    }
    let sandbox_key = authority
        .sandbox_key(target)
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let source_reference = format!("credit-stop:{sandbox_key}");
    let original_key = control_key(&sandbox_key, target)?;
    let family = format!("cmd_credit_{sandbox_key}_{original_key}");
    let personal = policy
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if !credit_interrupt_personal_policy(
        personal
            .as_ref()
            .map(|policy| policy.personal_owner_of(&parent)),
    ) {
        return Ok((TargetChanged, false));
    }
    // The unsuffixed original sorts before its fixed-width successors on
    // the _id index. Concurrent reservations use the same next ID and fence
    // the same source response in apply; neither edits the refused receipt.
    let current = if let Some(row) = store
        .agent_commands
        .find_one(doc! { "_id": { "$regex": format!("^{family}(_[0-9a-f]{{16}})?$") } })
        .sort(doc! { "_id": -1 })
        .session(&mut *session)
        .await?
    {
        let record = records::read(&row)?;
        let saved = retained_credit_stop(&row, &record)?.ok_or(CommandLedgerError::Corrupt)?;
        if !credit_interrupt_saved_target_matches(
            &saved.target,
            target,
            saved.payer.as_str(),
            parent.owner.as_str(),
        ) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let Some((binding, cancel)) = checked_cancel(store, &row, &record, Some(session)).await?
        else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Some(CreditInterruptAttempt {
            completed: record.status == AgentResponseStatus::Completed,
            undispatched_refusal: retryable_refusal(&row, &record),
            attempt: saved.attempt,
            receipt: CreditInterruptReceipt {
                agent: agent_id.clone(),
                agent_created_at: binding.agent_created_at,
                agent_runtime_generation: cancel.runtime_generation,
                turn: binding.turn_sequence,
                command: binding.command_id,
            },
            source: (binding.response_command_id, binding.response_id),
        })
    } else {
        None
    };
    let (attempt, original_source) = match credit_interrupt_reservation_step(current) {
        CreditInterruptReservationStep::Replay(receipt) => return Ok((Settled(receipt), false)),
        CreditInterruptReservationStep::Pending => return Ok((Pending, false)),
        CreditInterruptReservationStep::AttemptExhausted => {
            return Err(CommandLedgerError::Corrupt.into())
        }
        CreditInterruptReservationStep::Reserve { attempt, source } => (attempt, source),
    };
    if !matches_active_interrupt(payer, target, &agent) {
        return Ok((TargetChanged, false));
    }
    let turn_i64 = crate::store::sandbox_mongo::signed(*turn, "credit interrupt turn")
        .map_err(|_| CommandLedgerError::Invalid)?;
    let generation = crate::store::sandbox_mongo::signed(
        *agent_runtime_generation,
        "credit interrupt Agent generation",
    )
    .map_err(|_| CommandLedgerError::Invalid)?;
    let mut sources = store
        .agent_commands
        .find(doc! {
            "agent_id": agent_id.as_str(),
            "record.receipt.envelope.command.type": "message",
            "record.work.dispatch.turn_sequence": turn_i64,
            "record.work.dispatch.runtime_generation": generation,
        })
        .limit(2)
        .session(&mut *session)
        .await?;
    let source = sources.next(&mut *session).await.transpose()?;
    let additional = if source.is_some() {
        sources.next(&mut *session).await.transpose()?
    } else {
        None
    };
    match credit_interrupt_source_count(
        usize::from(source.is_some()) + usize::from(additional.is_some()),
    ) {
        CreditInterruptSourceCount::Missing => return Ok((Pending, false)),
        CreditInterruptSourceCount::Conflicting => return Err(CommandLedgerError::Conflict.into()),
        CreditInterruptSourceCount::Single => {}
    }
    let source = records::read(&source.ok_or(CommandLedgerError::Corrupt)?)?;
    let response_id = source
        .receipt
        .response_id
        .ok_or(CommandLedgerError::Corrupt)?;
    if !credit_interrupt_source_matches(
        original_source
            .as_ref()
            .map(|(command, response)| (command.as_str(), response.as_str())),
        source.receipt.envelope.command_id.as_str(),
        response_id.as_str(),
    ) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let policy_revision = personal.map_or(0, |policy| policy.revision);
    let key = attempt_key(&original_key, attempt);
    let command_id = AgentCommandId(format!("cmd_credit_{sandbox_key}_{key}"));
    let authority_id = format!("credit-stop:{key}");
    let now = std::time::SystemTime::now();
    let command = AgentCommand::Interrupt;
    let request = TargetedControlReservation {
        command: CommandReservation {
            binding: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id,
                agent_id: agent_id.clone(),
                owner: ResourceOwner::Person {
                    subject: parent.owner.clone(),
                },
                actor: ResourceActor::Api {
                    subject: layer2_core::SubjectId::new(CREDIT_ACTOR),
                    delegation_id: None,
                },
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: source_reference,
                },
                correlation_id: key.clone(),
                request_fingerprint: command
                    .fingerprint()
                    .map_err(|_| CommandLedgerError::Invalid)?,
                authorization: AgentAuthorizationRevision {
                    authority_id,
                    policy_revision: policy_revision.max(1),
                    grant_revision: None,
                    replay_principal: None,
                },
                command,
            },
            key_sha256: command_key_digest(&key)?,
            response_id: None,
            admitted_at: layer2_core::rfc3339_at(now),
            queue_deadline: layer2_core::rfc3339_at(now + MajorOpKind::Turn.hard_deadline()),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(&parent),
            policy: ResourcePolicyFence {
                sandbox_id: parent.id.clone(),
                sandbox_created_at: parent.created_at.clone(),
                policy_revision,
            },
            authority_deadline: None,
            admission_audit: None,
        },
        target: TargetedResponse {
            response_id,
            turn_sequence: *turn,
        },
        observed_agent_revision: agent.revision,
        revision_policy: Default::default(),
        agent_created_at: agent_created_at.clone(),
        retry_deadline: None,
    };
    request.validate()?;
    let (result, _) = apply::apply(
        store,
        &request,
        Mode::Reserve,
        None,
        None,
        None,
        Some(StopFence {
            authority,
            target,
            attempt,
        }),
        session,
    )
    .await?;
    let outcome = match result {
        TargetedControlInspection::Existing(_) => CreditInterruptApplyResult::Existing,
        TargetedControlInspection::NotAdmitted => CreditInterruptApplyResult::NotAdmitted,
        TargetedControlInspection::Missing => CreditInterruptApplyResult::Missing,
        TargetedControlInspection::MissingAfterOutputAdvance => {
            CreditInterruptApplyResult::MissingAfterOutputAdvance
        }
    };
    match credit_interrupt_apply_effect(outcome) {
        CreditInterruptApplyEffect::StagedPending => Ok((Pending, true)),
        CreditInterruptApplyEffect::StandingUnconfirmed => Ok((StandingUnconfirmed, false)),
        CreditInterruptApplyEffect::Corrupt => Err(CommandLedgerError::Corrupt.into()),
    }
}

// formal: no decision — Forward the recorded status, failure and five custody fields to cma_sandbox_domain::owner_pause::credit_interrupt_retryable.
pub(super) fn retryable_refusal(row: &Document, record: &AdmittedAgentCommand) -> bool {
    let status = match record.status {
        AgentResponseStatus::Queued => CreditInterruptStatus::Queued,
        AgentResponseStatus::InProgress => CreditInterruptStatus::InProgress,
        AgentResponseStatus::WaitingAction => CreditInterruptStatus::WaitingAction,
        AgentResponseStatus::Completed => CreditInterruptStatus::Completed,
        AgentResponseStatus::Failed => CreditInterruptStatus::Failed,
        AgentResponseStatus::Cancelled => CreditInterruptStatus::Cancelled,
    };
    let rejection = record
        .work
        .failure
        .as_ref()
        .map(|failure| match failure.code {
            CommandFailureCode::QueueTimeout => CreditInterruptRejection::QueueTimeout,
            CommandFailureCode::SandboxReviveTimeout => {
                CreditInterruptRejection::SandboxReviveTimeout
            }
            CommandFailureCode::AuthorityRevoked => CreditInterruptRejection::AuthorityRevoked,
            CommandFailureCode::AuthorityUnavailable => {
                CreditInterruptRejection::AuthorityUnavailable
            }
            CommandFailureCode::CredentialSetupRequired => {
                CreditInterruptRejection::CredentialSetupRequired
            }
            CommandFailureCode::ConnectionsRequired => {
                CreditInterruptRejection::ConnectionsRequired
            }
            CommandFailureCode::AgentUnavailable => CreditInterruptRejection::AgentUnavailable,
            CommandFailureCode::TargetTurnChanged => CreditInterruptRejection::TargetTurnChanged,
            CommandFailureCode::RuntimeUnavailable => CreditInterruptRejection::RuntimeUnavailable,
            CommandFailureCode::RuntimeLost => CreditInterruptRejection::RuntimeLost,
            CommandFailureCode::ExecutionFailed => CreditInterruptRejection::ExecutionFailed,
            CommandFailureCode::OwnerBudgetExhausted => {
                CreditInterruptRejection::OwnerBudgetExhausted
            }
            CommandFailureCode::TurnBudgetExhausted => {
                CreditInterruptRejection::TurnBudgetExhausted
            }
            CommandFailureCode::BudgetUnavailable => CreditInterruptRejection::BudgetUnavailable,
            CommandFailureCode::PlatformBudgetExhausted => {
                CreditInterruptRejection::PlatformBudgetExhausted
            }
            CommandFailureCode::SessionCapacityUnavailable => {
                CreditInterruptRejection::SessionCapacityUnavailable
            }
        });
    credit_interrupt_retryable(
        status,
        rejection,
        record.work.dispatch.is_none(),
        record.work.lease.is_none(),
        record.work.observation.is_none(),
        !row.contains_key(RECONCILIATION_MARKER),
        !row.contains_key("turn_cancel_outcome"),
    )
}

// formal: no decision — Preserve the initial command key. Append the ordered attempt for a successor.
fn attempt_key(original: &str, attempt: u64) -> String {
    if attempt == 0 {
        original.to_owned()
    } else {
        format!("{original}_{attempt:016x}")
    }
}

// formal: no decision — Use the existing canonical digest for the exact original turn coordinates.
fn control_key(sandbox_key: &str, target: &CreditStopTarget) -> Result<String, CommandLedgerError> {
    let CreditStopAction::Interrupt {
        agent,
        agent_created_at,
        agent_runtime_generation,
        turn,
    } = &target.action
    else {
        return Err(CommandLedgerError::Invalid);
    };
    layer2_core::profiles::content_digest(&(
        sandbox_key,
        agent,
        agent_created_at,
        agent_runtime_generation,
        turn,
    ))
    .map_err(|_| CommandLedgerError::Invalid)
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
    use layer2_core::sandbox::{
        agent_io::{
            CommandClaim, CommandDispatch, CommandFailure, CommandLease, CommandObservation,
        },
        AgentOperationDelivery,
    };

    #[test]
    fn retryable_refusal_uses_the_exact_failure_code_and_marker_presence() {
        use CommandFailureCode::*;

        let parent = active_sandbox("sbx_credit_retry");
        let agent = ready_agent(&parent, "agt_credit_retry");
        let mut record = request(&agent, &parent, "credit-retry")
            .record(1, 0, Some(7))
            .unwrap();
        record.status = AgentResponseStatus::Failed;
        assert!(!retryable_refusal(&doc! {}, &record));

        for (code, expected) in [
            (AuthorityRevoked, true),
            (QueueTimeout, true),
            (SandboxReviveTimeout, false),
            (AuthorityUnavailable, false),
            (CredentialSetupRequired, false),
            (ConnectionsRequired, false),
            (AgentUnavailable, false),
            (TargetTurnChanged, false),
            (RuntimeUnavailable, false),
            (RuntimeLost, false),
            (ExecutionFailed, false),
            (OwnerBudgetExhausted, false),
            (TurnBudgetExhausted, false),
            (BudgetUnavailable, false),
            (PlatformBudgetExhausted, false),
            (SessionCapacityUnavailable, false),
        ] {
            record.work.failure = Some(CommandFailure {
                code,
                at: record.receipt.admitted_at.clone(),
            });
            assert_eq!(retryable_refusal(&doc! {}, &record), expected, "{code:?}");
        }

        record.work.failure.as_mut().unwrap().code = AuthorityRevoked;
        for marker in [RECONCILIATION_MARKER, "turn_cancel_outcome"] {
            let mut row = doc! {};
            row.insert(marker, mongodb::bson::Bson::Null);
            assert!(!retryable_refusal(&row, &record), "{marker}");
        }
        let claim = CommandClaim {
            agent_id: agent.id.clone(),
            command_id: record.receipt.envelope.command_id.clone(),
            holder: "member".into(),
            fence: 1,
        };
        record.work.lease = Some(CommandLease {
            claim: claim.clone(),
            expires_at: record.queue_deadline.clone(),
        });
        assert!(!retryable_refusal(&doc! {}, &record));
        record.work.lease = None;

        record.work.dispatch = Some(CommandDispatch {
            claim,
            operation_sequence: 1,
            turn_sequence: 7,
            runtime_generation: 1,
            fenced_at: record.receipt.admitted_at.clone(),
            delivery: AgentOperationDelivery::DispatchFenced,
        });
        assert!(!retryable_refusal(&doc! {}, &record));
        record.work.dispatch = None;

        record.work.observation = Some(CommandObservation {
            event_cursor: 1,
            delivery: AgentOperationDelivery::WriteConfirmed,
        });
        assert!(!retryable_refusal(&doc! {}, &record));
        record.work.observation = None;
        assert!(retryable_refusal(&doc! {}, &record));

        record.status = AgentResponseStatus::Cancelled;
        assert!(!retryable_refusal(&doc! {}, &record));
    }
}
