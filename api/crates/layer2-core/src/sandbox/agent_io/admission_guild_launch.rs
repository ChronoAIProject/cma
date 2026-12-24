//! Admission of the one command an owner's Guild launch grant allows.
use crate::guild_shares::launch::GuildLaunchAdmission;
use crate::rfc3339_at;
use crate::sandbox::store::SandboxMutationGuard;

use super::*;

impl AgentCommandService {
    /// Reserve one appended text message for the grant's Agent in the
    /// owner's name. The caller has read the grant; the store proves it
    /// again and records the use in the reservation's own transaction, so a
    /// grant that ended in between admits nothing. No credential is read,
    /// and nothing but the message text comes from outside.
    pub(crate) async fn admit_guild_launch(
        &self,
        admission: &GuildLaunchAdmission,
        text: &str,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let grant = &admission.grant;
        let started_at = SystemTime::now();
        let command = AgentCommand::message(text).canonical()?;
        if let AgentCommand::Message { input, .. } = &command {
            input.clone().into_text()?;
        }
        let key_sha256 = command_key_digest(&admission.use_key)?;
        let target = ResourceTarget::Agent {
            agent_id: grant.agent_id.clone(),
        };
        let capability = command_capability(&command);
        let authorized = bounded(self.access.authorize_guild_launch(
            &grant.owner,
            &target,
            capability,
        ))
        .await??;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let actor = AgentActor::Api {
            subject: grant.owner.clone(),
            delegation_id: None,
        };
        let command_id = AgentCommandId::generate();
        let request = CommandReservation {
            binding: None,
            envelope: AgentCommandEnvelope {
                continuation: None,
                schema_version: AGENT_IO_SCHEMA_VERSION,
                command_id: command_id.clone(),
                agent_id: agent.id.clone(),
                owner: AgentOwner::Person {
                    subject: grant.owner.clone(),
                },
                actor: actor.clone(),
                source: AgentCommandSource {
                    kind: AgentSourceKind::Api,
                    reference: command_id.to_string(),
                },
                correlation_id: command_id.to_string(),
                request_fingerprint: command.fingerprint()?,
                authorization: grant.command_authority(),
                command,
            },
            key_sha256,
            response_id: Some(AgentResponseId::generate()),
            admitted_at: rfc3339_at(started_at),
            queue_deadline: rfc3339_at(started_at + prepare::QUEUE_LIFETIME),
            queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
            expected_agent_revision: agent.revision,
            parent: SandboxMutationGuard::capture(&authorized.snapshot.lineage.sandbox),
            policy: authorized.snapshot.fence(),
            authority_deadline: authorized.decision.revalidation_deadline(capability),
            admission_audit: Some(authorized.authorization_audit(&actor, &target, capability)?),
        }
        .with_admission_queue_deadline(agent);
        let expected = request.clone();
        let requires_funding = self
            .require_model_credit(&request.envelope.command)
            .is_err();
        let mut deferred = self.model_credit_refusal();
        let result = self
            .reserve_with_model_credit(
                &authorized,
                &target,
                request,
                model_credit::ReservationPolicy {
                    requires_funding,
                    may_refresh: false,
                    sandbox_fence: None,
                    retained_append: None,
                    guild_launch: Some(admission),
                },
                &mut deferred,
            )
            .await;
        deferred.settle().await?;
        let record = match result?? {
            CommandReservationResult::Created(record)
            | CommandReservationResult::Existing(record) => *record,
        };
        let CommandReservationResult::Existing(record) = expected.replay(record)? else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Ok(CommandStatusView::from_record(&record))
    }
}
