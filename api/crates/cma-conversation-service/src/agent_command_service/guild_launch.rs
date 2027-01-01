//! Admission of the two commands an owner's Guild launch grant allows: the
//! message that starts a turn, and the interrupt of that same turn once the
//! grant has ended.
use super::*;
use layer2_core::{
    guild_shares::launch::{GuildLaunchAdmission, GuildLaunchGrant},
    rfc3339_at,
    sandbox::store::SandboxMutationGuard,
};

/// One command for the grant's Agent, in the owner's name and under the
/// grant's own authority. `authorized` is the grant's authority for it.
// formal: no decision — Build one command of the owner under the authority of the grant.
fn reservation(
    grant: &GuildLaunchGrant,
    authorized: &AuthorizedResource,
    command: AgentCommand,
    key_sha256: String,
    response_id: Option<AgentResponseId>,
) -> Result<CommandReservation, CommandAdmissionError> {
    let started_at = SystemTime::now();
    let target = ResourceTarget::Agent {
        agent_id: grant.agent_id.clone(),
    };
    let capability = command_capability(&command);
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
    Ok(CommandReservation {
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
        response_id,
        admitted_at: rfc3339_at(started_at),
        queue_deadline: rfc3339_at(started_at + COMMAND_QUEUE_LIFETIME),
        queue_capacity: MAX_COMMAND_QUEUE_CAPACITY,
        expected_agent_revision: agent.revision,
        parent: SandboxMutationGuard::capture(&authorized.snapshot.lineage.sandbox),
        policy: authorized.snapshot.fence(),
        authority_deadline: authorized.decision.revalidation_deadline(capability),
        admission_audit: Some(authorized.authorization_audit(&actor, &target, capability)?),
    })
}

impl AgentCommandService {
    /// Reserve one appended text message for the grant's Agent in the
    /// owner's name. The caller has read the grant; the store proves it
    /// again and records the use in the reservation's own transaction, so a
    /// grant that ended in between admits nothing. No credential is read,
    /// and nothing but the message text comes from outside.
    // formal: no decision — Reserve one text message under the grant and settle a refused hold before the answer leaves.
    pub async fn admit_guild_launch(
        &self,
        admission: &GuildLaunchAdmission,
        text: &str,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let grant = &admission.grant;
        let command = AgentCommand::message(text).canonical()?;
        if let AgentCommand::Message { input, .. } = &command {
            agent_input_into_text(input.clone())?;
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
        let response = Some(AgentResponseId::generate());
        let request = reservation(grant, &authorized, command, key_sha256, response)?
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

    /// Reserve an interrupt of the turn `target` names, under the grant's
    /// own authority. The store admits it only while that turn is the
    /// Agent's running turn and a command of this same grant began it, so
    /// it reaches no turn of the owner's. `key` names the attempt: however
    /// often it is presented, it reserves one command.
    ///
    /// A reserved interrupt is a request. The turn has stopped when its own
    /// command says so.
    // formal: no decision — Reserve the Stop of the named turn under the grant and fence its answer.
    pub async fn stop_guild_launch(
        &self,
        grant: &GuildLaunchGrant,
        target: TargetedResponse,
        key: &str,
    ) -> Result<(), CommandAdmissionError> {
        let command = AgentCommand::Interrupt;
        let key_sha256 = command_key_digest(key)?;
        let resource = ResourceTarget::Agent {
            agent_id: grant.agent_id.clone(),
        };
        let capability = command_capability(&command);
        let authorized = bounded(self.access.authorize_guild_launch(
            &grant.owner,
            &resource,
            capability,
        ))
        .await??;
        let command = reservation(grant, &authorized, command, key_sha256, None)?;
        let mut request = TargetedControlReservation::from_prepared(&authorized, command, target)?;
        // The turn keeps writing output while it is asked to stop.
        request.revision_policy = ControlRevisionPolicy::PublicCancel;
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store.reserve_targeted_control(request.clone()),
            )
            .await;
        self.fence(&authorized, &resource, capability).await?;
        let result = result??;
        let result = request.replay(result.record, Some(result.binding))?;
        self.notify_new_cancel(&request.command.envelope, &result.record)
            .await;
        Ok(())
    }
}
