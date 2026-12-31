use cma_core_store::credit_standing::owner_pause::CreditInterruptProgress as InterruptOutcome;
use cma_core_store::credit_standing::owner_pause::OwnerPauseCause;
use cma_core_store::credit_standing::{CreditStopAction, CreditStopTarget};
use layer2_core::ids::AgentCommandId;
use layer2_core::resource_access::{ResourceActor, ResourceOwner, ResourcePolicyFence};
use layer2_core::sandbox::agent_io::{
    command_key_digest, AgentAuthorizationRevision, AgentCommand, AgentCommandEnvelope,
    AgentCommandSource, AgentResponseStatus, AgentSourceKind, CommandLedgerError,
    CommandReservation, TargetedControlInspection, TargetedControlReservation, TargetedResponse,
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
    matches_active_target, CreditInterruptProgress, CreditInterruptReceipt, CreditPauseAuthority,
};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, CommitOutcome,
    MongoSandboxStore,
};
use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};

use super::super::{control_resources, records, ApplyError};
use super::{apply, checked_cancel, Mode};

mod authority;
pub(super) use authority::retained_credit_stop;

const CREDIT_ACTOR: &str = "cma-credit-stop";

pub(super) struct StopFence<'a> {
    authority: CreditPauseAuthority<'a>,
    target: &'a CreditStopTarget,
}

impl StopFence<'_> {
    // formal: no decision — Encode the exact reservation inputs alongside the existing targeted binding.
    pub(super) fn retained(self, policy: &ResourcePolicyFence) -> Result<Document, ApplyError> {
        let OwnerPauseCause::CreditStop(episode) = self.authority.cause;
        let (payer, service, episode) = episode.key();
        let signed = |value| i64::try_from(value).map_err(|_| CommandLedgerError::Invalid);
        Ok(doc! {
            "payer": payer,
            "service": service,
            "episode": signed(episode)?,
            "sandbox": self.target.sandbox.as_str(),
            "sandbox_created_at": &self.target.sandbox_created_at,
            "sandbox_runtime_generation": signed(self.target.runtime_generation)?,
            "policy_revision": signed(policy.policy_revision)?,
        })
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
    // formal: blocked — Reserve or recover the exact credit-owned interrupt. | MongoDB driver | Reuse targeted-control admission and pass its original session to the stop-only fence. | credit_pause_verifies_exact_settled_interrupt
    pub(crate) async fn reserve_credit_interrupt(
        &self,
        target: &CreditStopTarget,
        authority: CreditPauseAuthority<'_>,
    ) -> Result<CreditInterruptProgress, SandboxStoreError> {
        use crate::store::mongo_request_unavailable;
        use InterruptOutcome::{Pending, Settled, StandingUnconfirmed, TargetChanged};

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
                return match error {
                    ApplyError::Domain(
                        CommandLedgerError::NotFound
                        | CommandLedgerError::StaleClaim
                        | CommandLedgerError::NotAdmissible,
                    ) => Ok(TargetChanged),
                    ApplyError::Domain(
                        CommandLedgerError::Conflict
                        | CommandLedgerError::ControlBusy
                        | CommandLedgerError::QueueFull,
                    ) => Ok(Pending),
                    ApplyError::Domain(error) => {
                        Err(crate::store::agent_commands::binding::domain_error(error))
                    }
                    ApplyError::Driver(error) if is_confirmed_body_retry(&error) => Ok(Pending),
                    ApplyError::Driver(error) => Err(mongo_request_unavailable(error)),
                };
            }
        };
        if matches!(progress, Settled(_) | TargetChanged | StandingUnconfirmed) || !created {
            session
                .abort_guarded()
                .await
                .map_err(mongo_request_unavailable)?;
            session.disarm();
            return Ok(progress);
        }
        let mut session = session.disarm();
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                self.notify_agent_command_admitted_for_sandbox(&target.sandbox);
                Ok(Pending)
            }
            CommitOutcome::Retry(_) | CommitOutcome::Unknown(_) => Ok(Pending),
            CommitOutcome::Failed(error) => Err(mongo_request_unavailable(error)),
        }
    }
}

// formal: blocked — Inspect the exact original credit control before authorizing a fresh reservation. | MongoDB driver | Use the same resource, policy and original response reads as targeted-control admission. | credit_pause_verifies_exact_settled_interrupt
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
        control_resources::read(store, agent_id, None, session).await?;
    if !matches_active_target(payer, target, &parent)
        || agent.owner != parent.owner
        || agent.sandbox_id != parent.id
        || agent.created_at != *agent_created_at
        || agent.conversation.runtime_generation != Some(*agent_runtime_generation)
    {
        return Ok((TargetChanged, false));
    }
    let sandbox_key = authority
        .sandbox_key(target)
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let source_reference = format!("credit-stop:{sandbox_key}");
    let key = control_key(&sandbox_key, target)?;
    let command_id = AgentCommandId(format!("cmd_credit_{sandbox_key}_{key}"));
    let authority_id = format!("credit-stop:{key}");
    let receipt = CreditInterruptReceipt {
        agent: agent_id.clone(),
        agent_created_at: agent_created_at.clone(),
        agent_runtime_generation: *agent_runtime_generation,
        turn: *turn,
        command: command_id.clone(),
    };
    let personal = policy
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if personal
        .as_ref()
        .is_some_and(|policy| policy.personal_owner_of(&parent) != Ok(true))
    {
        return Ok((TargetChanged, false));
    }
    if let Some(row) = store
        .agent_commands
        .find_one(doc! { "_id": command_id.as_str() })
        .session(&mut *session)
        .await?
    {
        let record = records::read(&row)?;
        let saved = retained_credit_stop(&row, &record)?.ok_or(CommandLedgerError::Corrupt)?;
        if saved.target != *target || saved.payer != parent.owner {
            return Err(CommandLedgerError::Corrupt.into());
        }
        let Some((binding, cancel)) = checked_cancel(store, &row, &record, Some(session)).await?
        else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        if binding.command_id != receipt.command
            || binding.agent_created_at != receipt.agent_created_at
            || binding.turn_sequence != receipt.turn
            || cancel.runtime_generation != *agent_runtime_generation
            || record.receipt.envelope.agent_id != receipt.agent
        {
            return Err(CommandLedgerError::Corrupt.into());
        }
        return Ok((
            if record.status == AgentResponseStatus::Completed {
                Settled(receipt)
            } else {
                Pending
            },
            false,
        ));
    }
    if agent.conversation.active_turn != Some(*turn) {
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
    let Some(source) = sources.next(&mut *session).await.transpose()? else {
        return Ok((Pending, false));
    };
    if sources.next(&mut *session).await.transpose()?.is_some() {
        return Err(CommandLedgerError::Conflict.into());
    }
    let source = records::read(&source)?;
    let response_id = source
        .receipt
        .response_id
        .ok_or(CommandLedgerError::Corrupt)?;
    let policy_revision = personal.map_or(0, |policy| policy.revision);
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
        Some(StopFence { authority, target }),
        session,
    )
    .await?;
    match result {
        TargetedControlInspection::Existing(_) => Ok((Pending, true)),
        TargetedControlInspection::NotAdmitted => Ok((StandingUnconfirmed, false)),
        _ => Err(CommandLedgerError::Corrupt.into()),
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
