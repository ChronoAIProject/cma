use crate::sandbox::agent_io::AdmissionIntegrity as _;
use std::{sync::Arc, time::SystemTime};

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_authority, turn_execution_proof, turn_lineage, turn_profile, turn_readiness, turn_scope,
    AuthorityCheck, AuthorityStep, ExecutionProof,
    PolicyStamp, ProfileSkill, ReadinessProbe, TurnLineage, TurnOwner, TurnProfile, TurnScope,
};

use crate::ids::AgentCommandId;
use crate::resource_access::{
    AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStoreError, ResourceCapability,
    ResourcePolicyFence, ResourceTarget, MAX_MEMBERSHIP_AGE,
};
use crate::{AgentId, Caller, Capability, SubjectId};

use super::{AgentActor, AgentCommandEnvelope, AgentOwner, AgentSourceKind, TargetedResponse};

mod credit_interrupt;
use credit_interrupt::CreditExecution;

/// Immutable coordinates projected by the resource store from a committed
/// credit stop reservation after it verifies the original dispatch and target.
#[derive(Debug, PartialEq, Eq)]
pub struct CreditInterruptReservation {
    pub payer: SubjectId,
    pub service: String,
    pub restricted_since_revision: u64,
    pub command: AgentCommandId,
    pub policy: ResourcePolicyFence,
    pub agent: AgentId,
    pub agent_created_at: String,
    pub agent_runtime_generation: u64,
    pub sandbox_runtime_generation: u64,
    pub response: TargetedResponse,
}

/// Opaque, nonrenewing permission for exactly one command. No bearer or renewable
/// credential is retained. The custody adapter must independently authenticate
/// the actual actor before asking the resource service to issue this proof.
#[derive(Clone)]
pub struct CommandExecutionAuthorization {
    caller: Caller,
    access: ResourceAccessService,
    fence: Arc<CommandExecutionFence>,
    source_guard: Option<Arc<dyn super::CommandSourceGuard>>,
}

/// Consumed inside the same store transaction as the dispatch claim and parent
/// write. Its private fields prevent callers from supplying an unchecked policy,
/// changing the command identity or extending the captured authority lifetime.
pub struct CommandExecutionFence {
    authority: ExecutionAuthority,
    envelope: AgentCommandEnvelope,
    pending_interrupt: Option<Box<super::AdmittedAgentCommand>>,
    capability: ResourceCapability,
    deadline: tokio::time::Instant,
}

enum ExecutionAuthority {
    Resource(AuthorizedResource),
    CreditInterrupt(CreditExecution),
}

impl std::fmt::Debug for CommandExecutionFence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandExecutionFence")
            .field("command_id", &self.envelope.command_id)
            .field("agent_id", &self.envelope.agent_id)
            .field("capability", &self.capability)
            .finish_non_exhaustive()
    }
}

impl ResourceAccessService {
    /// Obtain fresh mutation evidence using the authenticated actor's credential.
    /// Resource ownership remains independent of that actor's credential custody.
    pub async fn authorize_command_execution(
        &self,
        context: &CallerContext,
        credential: &str,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceAccessError> {
        validate_actor(&context.caller, envelope)?;
        if !context.validate_principal() || context.actor != envelope.actor {
            return Err(AccessError::NotFound.into());
        }
        let started_at = SystemTime::now();
        let deadline = tokio::time::Instant::now() + MAX_MEMBERSHIP_AGE;
        let deadline = context
            .credential_deadline()
            .map_or(deadline, |expiry| deadline.min(expiry));
        let authorized = self
            .authorize(
                context,
                Some(credential),
                &target(envelope),
                super::admission_service::command_capability(&envelope.command),
                AccessPurpose::Mutation { started_at },
            )
            .await?;
        self.execution_authorization(context.caller.clone(), envelope, authorized, deadline)
    }

    /// Compatibility for authorizers that only supply personal custody. This
    /// cannot authorize a shared resource, an org owner or a substituted actor.
    // formal: blocked — Require the direct personal owner after actor validation. | Resource policy and caller proof | turn_execution_proof refuses a delegated actor or a different owner before the personal policy read. | sandbox::agent_reads_tests::command_admission_tests::execution::view_grant_members_and_actor_substitution_cannot_obtain_execution_proof
    pub async fn authorize_personal_command_execution(
        &self,
        caller: &Caller,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceAccessError> {
        validate_actor(caller, envelope)?;
        let personal = ExecutionProof::Personal {
            owner: owner_stamp(&envelope.owner),
            caller: caller.subject.as_str(),
            delegated: matches!(&envelope.actor, AgentActor::Api { delegation_id: Some(_), .. }),
        };
        if !turn_execution_proof(personal) {
            return Err(AccessError::NotFound.into());
        }
        let deadline = tokio::time::Instant::now() + MAX_MEMBERSHIP_AGE;
        let authorized = self
            .authorize_personal(
                caller,
                &target(envelope),
                super::admission_service::command_capability(&envelope.command),
            )
            .await?;
        self.execution_authorization(caller.clone(), envelope, authorized, deadline)
    }

    /// Authority for one command admitted under an owner's Guild launch
    /// grant: its message, or the interrupt of the turn that message began.
    /// The caller has proved the grant against its records; no credential
    /// is read, and the proof carries none of the owner's own capabilities.
    // formal: blocked — Preserve the Guild message and Interrupt allowance. | Live resource policy and issued grant | turn_execution_proof checks original envelope validity and launch class before issuing a fence. | sandbox::agent_reads_tests::command_admission_tests::execution::execution_grant_requires_the_original_owner_and_message_or_interrupt
    pub(crate) async fn authorize_guild_launch_execution(
        &self,
        owner: &crate::SubjectId,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceAccessError> {
        let guild = ExecutionProof::Guild {
            valid: envelope.validate_integrity().is_ok(),
            launch: envelope.has_guild_launch_authority(),
            message: matches!(envelope.command, super::AgentCommand::Message { .. }),
            interrupt: matches!(envelope.command, super::AgentCommand::Interrupt),
        };
        if !turn_execution_proof(guild) {
            return Err(AccessError::NotFound.into());
        }
        let capability = super::admission_service::command_capability(&envelope.command);
        let authorized = self
            .authorize_guild_launch(owner, &target(envelope), capability)
            .await?;
        let deadline = tokio::time::Instant::now() + MAX_MEMBERSHIP_AGE;
        self.execution_authorization(authorized.caller.clone(), envelope, authorized, deadline)
    }

    /// Project the owner from the grant already judged against its records.
    // formal: blocked — Read the original grant before authorizing its owner. | Guild grant records | turn_execution_proof accepts only the original message or its Interrupt. | sandbox::agent_reads_tests::command_admission_tests::execution::execution_grant_requires_the_original_owner_and_message_or_interrupt
    pub async fn authorize_guild_grant_execution(
        &self,
        grant: &crate::guild_shares::launch::GuildLaunchGrant,
        envelope: &AgentCommandEnvelope,
    ) -> Result<CommandExecutionAuthorization, ResourceAccessError> {
        let admits = grant.admits(envelope);
        let evidence = ExecutionProof::Grant {
            admits,
            interrupts: !admits && grant.interrupts(envelope),
        };
        if !turn_execution_proof(evidence) {
            return Err(AccessError::NotFound.into());
        }
        self.authorize_guild_launch_execution(&grant.owner, envelope)
            .await
    }

    // formal: blocked — Bind the issued owner and authority before setting the revalidation deadline. | Resource scope, binding proof and live deadline | turn_execution_proof checks both owner classes, binding and launch evidence before the existing fence. | sandbox::agent_reads_tests::command_admission_tests::execution::shared_admin_executes_once_with_actual_actor_and_retained_owner
    fn execution_authorization(
        &self,
        caller: Caller,
        envelope: &AgentCommandEnvelope,
        authorized: AuthorizedResource,
        deadline: tokio::time::Instant,
    ) -> Result<CommandExecutionAuthorization, ResourceAccessError> {
        let scope = authorized.snapshot.scope(&target(envelope))?;
        let owner = ExecutionProof::Owner {
            scope: owner_stamp(&scope.owner),
            envelope: owner_stamp(&envelope.owner),
        };
        if !turn_execution_proof(owner) {
            return Err(AccessError::NotFound.into());
        }
        let binding = authorized.binding_authority();
        let issued = ExecutionProof::Binding {
            proof: binding.is_some(),
            binding: envelope.authorization.authority_id.starts_with("binding:"),
            launch: envelope.has_guild_launch_authority(),
            guild: authorized.decision.is_guild_launch(),
        };
        if !turn_execution_proof(issued) {
            return Err(AccessError::NotFound.into());
        }
        if let Some(proof) = binding {
            proof.require_command(envelope).map_err(|_| ResourceAccessStoreError::Conflict)?;
        }
        let capability = super::admission_service::command_capability(&envelope.command);
        let deadline = authorized
            .decision
            .revalidation_deadline(capability)
            .map_or(deadline, |membership| membership.min(deadline));
        let fence = Arc::new(CommandExecutionFence {
            authority: ExecutionAuthority::Resource(authorized),
            envelope: envelope.clone(),
            pending_interrupt: None,
            capability,
            deadline,
        });
        fence.require_current()?;
        Ok(CommandExecutionAuthorization {
            caller,
            access: self.clone(),
            fence,
            source_guard: None,
        })
    }
}

impl CommandExecutionAuthorization {
    pub(super) fn plan_interrupt(&mut self, command: &super::AdmittedAgentCommand) -> bool {
        let target = self
            .interrupt_readiness_target(&command.receipt.envelope)
            .is_some();
        let fence = target.then(|| Arc::get_mut(&mut self.fence)).flatten();
        if !turn_readiness(ReadinessProbe::Pin {
            target,
            unique: fence.is_some(),
        }) {
            return false;
        }
        let Some(fence) = fence else {
            return false;
        };
        fence.pending_interrupt = Some(Box::new(command.clone()));
        true
    }

    pub(in crate::sandbox) fn continuation_envelope(&self) -> Option<&AgentCommandEnvelope> {
        self.fence
            .envelope
            .continuation
            .as_ref()
            .map(|_| &self.fence.envelope)
    }
    pub fn with_source_guard(mut self, guard: Arc<dyn super::CommandSourceGuard>) -> Self {
        self.source_guard = Some(guard);
        self
    }

    // formal: open — Require a source guard for a continuation using the retained continuation and actual guard presence. | cma_operation_runner::fenced_timeout::turn_rules::turn_authority
    pub fn require_source_guard(&self) -> Result<(), ResourceAccessError> {
        let source = AuthorityCheck::Source {
            continuation: self.fence.envelope.continuation.is_some(),
            guard: self.source_guard.is_some(),
        };
        if turn_authority(source) == AuthorityStep::NotFound {
            return Err(AccessError::NotFound.into());
        }
        Ok(())
    }

    pub fn caller(&self) -> &Caller {
        &self.caller
    }

    pub fn fence(&self) -> Arc<CommandExecutionFence> {
        self.fence.clone()
    }

    pub fn interrupt_readiness_target(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Option<(&crate::sandbox::Agent, &crate::sandbox::Sandbox)> {
        if !turn_readiness(ReadinessProbe::Interrupt {
            interrupt: matches!(envelope.command, super::AgentCommand::Interrupt),
        }) {
            return None;
        }
        self.readiness_target(envelope)
    }

    /// A queued follow-up may wait on this observation. Claim and execution
    /// still revalidate the current authority and target.
    pub fn readiness_target(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Option<(&crate::sandbox::Agent, &crate::sandbox::Sandbox)> {
        if !turn_readiness(ReadinessProbe::Envelope {
            continuation: envelope.continuation.is_some(),
            guarded: self.source_guard.is_some(),
        }) {
            return None;
        }
        self.fence.require_envelope(envelope).ok()?;
        let lineage = &self.fence.issuing_snapshot().lineage;
        let agent = lineage.agent.as_ref()?;
        turn_readiness(ReadinessProbe::Target {
            interactive: envelope.is_interactive_followup(),
            interrupt: matches!(envelope.command, super::AgentCommand::Interrupt),
        })
        .then_some((agent, &lineage.sandbox))
    }

    pub(super) fn ready_append(&self, envelope: &AgentCommandEnvelope) -> bool {
        turn_readiness(ReadinessProbe::Append {
            ordinary: envelope.is_ordinary_append(),
            startup: envelope.has_startup_command_authority(),
        })
            && self
                .readiness_target(envelope)
                .is_some_and(|(agent, parent)| {
                    turn_readiness(ReadinessProbe::ReadyAppend {
                        ready: agent.status == crate::sandbox::AgentStatus::Ready,
                        active: parent.status == crate::sandbox::SandboxStatus::Active,
                    })
                })
    }

    // formal: blocked — Recheck the source and read a fresh snapshot under the original deadline. | Async source and resource reads | turn_authority routes the observed failures. The store supplies the snapshot for validate_snapshot. | sandbox::binding::service_tests::continuation_tests::continuation_is_exact_parent_append_replay_and_fresh_source_authority
    pub async fn current_snapshot(&self) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        self.fence.require_current()?;
        self.require_source_guard()?;
        if let Some(guard) = &self.source_guard {
            let check = tokio::time::timeout_at(self.fence.deadline, guard.check(&self.fence.envelope))
                .await;
            let failure = match check {
                Ok(Ok(())) => None,
                Ok(Err(super::CommandAuthorizationError::Revoked)) => Some(AuthorityCheck::Revoked),
                Ok(Err(super::CommandAuthorizationError::Unavailable)) => {
                    Some(AuthorityCheck::Unavailable)
                }
                Ok(Err(super::CommandAuthorizationError::RenewalRequired)) => {
                    Some(AuthorityCheck::RenewalRequired)
                }
                Err(_) => Some(AuthorityCheck::GuardTimeout),
            };
            if let Some(failure) = failure {
                return match turn_authority(failure) {
                    AuthorityStep::NotFound => Err(AccessError::NotFound.into()),
                    _ => Err(ResourceAccessStoreError::Unavailable.into()),
                };
            }
        }
        let snapshot = tokio::time::timeout_at(self.fence.deadline, async {
            match &self.fence.authority {
                ExecutionAuthority::Resource(authorized) => {
                    self.access
                        .current_read_snapshot(
                            authorized,
                            &self.fence.target(),
                            self.fence.capability,
                        )
                        .await
                }
                ExecutionAuthority::CreditInterrupt(credit) => {
                    credit.current_snapshot(&self.access).await
                }
            }
        })
        .await
        .map_err(|_| match turn_authority(AuthorityCheck::SnapshotTimeout) {
            AuthorityStep::Revalidate => AccessError::RevalidationRequired,
            _ => AccessError::NotFound,
        })??;
        self.fence.validate_snapshot(&snapshot)?;
        Ok(snapshot)
    }
}

impl CommandExecutionFence {
    // formal: no decision — Borrow the exact committed credit reservation for the transactional bind.
    pub fn credit_interrupt_reservation(&self) -> Option<&CreditInterruptReservation> {
        match &self.authority {
            ExecutionAuthority::CreditInterrupt(credit) => Some(&credit.reservation),
            ExecutionAuthority::Resource(_) => None,
        }
    }

    // formal: no decision — Borrow the original snapshot from the stored authority variant.
    fn issuing_snapshot(&self) -> &ResourceAccessSnapshot {
        match &self.authority {
            ExecutionAuthority::Resource(authorized) => &authorized.snapshot,
            ExecutionAuthority::CreditInterrupt(credit) => &credit.snapshot,
        }
    }

    /// The exact unclaimed record to reselect atomically before dispatch.
    pub fn pending_interrupt(&self) -> Option<&super::AdmittedAgentCommand> {
        self.pending_interrupt.as_deref()
    }

    pub fn binding_authority(
        &self,
    ) -> Option<&crate::sandbox::binding::BindingConversationAuthority> {
        match &self.authority {
            ExecutionAuthority::Resource(authorized) => authorized.binding_authority(),
            ExecutionAuthority::CreditInterrupt(_) => None,
        }
    }

    pub fn authorization_audit(
        &self,
    ) -> Result<crate::resource_access::ResourceAuthorizationAudit, ResourceAccessError> {
        self.require_current()?;
        match &self.authority {
            ExecutionAuthority::Resource(authorized) => authorized.authorization_audit(
                &self.envelope.actor,
                &self.target(),
                self.capability,
            ),
            // Its typed reservation and dispatch are recorded together in the command ledger.
            ExecutionAuthority::CreditInterrupt(_) => Err(AccessError::NotFound.into()),
        }
    }

    pub fn target(&self) -> ResourceTarget {
        target(&self.envelope)
    }

    // formal: open — Select the resource or committed credit check under the monotonic deadline. Each authority callback still decides current permission. | cma_operation_runner::fenced_timeout::turn_rules::turn_authority
    pub fn require_current(&self) -> Result<(), ResourceAccessError> {
        let window = AuthorityCheck::Window {
            remaining: self
                .deadline
                .saturating_duration_since(tokio::time::Instant::now())
                .as_nanos(),
            credit: matches!(self.authority, ExecutionAuthority::CreditInterrupt(_)),
        };
        match (turn_authority(window), &self.authority) {
            (AuthorityStep::Resource, ExecutionAuthority::Resource(authorized)) => {
                authorized.decision.require(self.capability)?;
                Ok(())
            }
            (AuthorityStep::Credit, ExecutionAuthority::CreditInterrupt(credit)) => {
                credit.require_queue_window()
            }
            _ => Err(AccessError::RevalidationRequired.into()),
        }
    }

    pub fn require_envelope(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<(), ResourceAccessError> {
        self.require_current()?;
        if self.envelope != *envelope {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        Ok(())
    }

    /// The store supplies this aggregate from its own current transaction. This
    /// also refuses ID reuse, moved ancestry and changed pinned Agent profiles.
    // formal: open — Check policy, scope and ancestry, then enforce the committed credit target when present. Scope validation and the current authority callback remain separate producers. | cma_operation_runner::fenced_timeout::turn_rules::turn_authority
    pub fn validate_snapshot(
        &self,
        snapshot: &ResourceAccessSnapshot,
    ) -> Result<(), ResourceAccessError> {
        self.require_current()?;
        let original = self.issuing_snapshot();
        let expected = original.fence();
        let observed = snapshot.fence();
        let policy = AuthorityCheck::Policy {
            original: PolicyStamp {
                sandbox: expected.sandbox_id.as_str(),
                created_at: &expected.sandbox_created_at,
                revision: expected.policy_revision,
            },
            current: PolicyStamp {
                sandbox: observed.sandbox_id.as_str(),
                created_at: &observed.sandbox_created_at,
                revision: observed.policy_revision,
            },
        };
        if turn_authority(policy) != AuthorityStep::ReadScope {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        let observed_scope = snapshot.scope(&self.target())?;
        let original_scope = original.scope(&self.target())?;
        let scope = AuthorityCheck::Scope {
            exact: turn_scope(scope_stamp(&original_scope), scope_stamp(&observed_scope)),
        };
        if turn_authority(scope) != AuthorityStep::CheckLineage {
            return Err(ResourceAccessStoreError::Conflict.into());
        }
        let lineage = AuthorityCheck::Lineage {
            exact: same_ancestry(&original.lineage, &snapshot.lineage),
            credit: matches!(self.authority, ExecutionAuthority::CreditInterrupt(_)),
        };
        match (turn_authority(lineage), &self.authority) {
            (AuthorityStep::Accept, ExecutionAuthority::Resource(_)) => Ok(()),
            (AuthorityStep::Credit, ExecutionAuthority::CreditInterrupt(credit)) => {
                credit.require_target(snapshot)
            }
            _ => Err(ResourceAccessStoreError::Conflict.into()),
        }
    }
}

// formal: blocked — Check the original actor, caller and source. | Envelope validation and ordinary subject projection | turn_execution_proof enforces the personal, binding and delegated source restrictions. | sandbox::agent_reads_tests::command_admission_tests::execution::view_grant_members_and_actor_substitution_cannot_obtain_execution_proof
fn validate_actor(
    caller: &Caller,
    envelope: &AgentCommandEnvelope,
) -> Result<(), ResourceAccessError> {
    let actor = ExecutionProof::Actor {
        valid: envelope.validate_integrity().is_ok(),
        api: envelope.source.kind == AgentSourceKind::Api,
        ui: envelope.source.kind == AgentSourceKind::UserInterface,
        sandbox: caller.authorization.allows(Capability::UseOwnSandboxes),
        binding_only: caller.authorization == crate::Authorization::new([Capability::UseBindingConversations]),
        binding: envelope.authorization.authority_id.starts_with("binding:"),
        subject: envelope.actor.ordinary_subject().map(|subject| subject.as_str()),
        caller: caller.subject.as_str(),
        delegated: matches!(&envelope.actor, AgentActor::Api { delegation_id: Some(_), .. }),
        delegation_authority: envelope.authorization.authority_id.starts_with("delegated:"),
    };
    if !turn_execution_proof(actor) {
        return Err(AccessError::NotFound.into());
    }
    Ok(())
}

fn target(envelope: &AgentCommandEnvelope) -> ResourceTarget {
    ResourceTarget::Agent {
        agent_id: envelope.agent_id.clone(),
    }
}

pub(in crate::sandbox) fn operation_error(
    error: ResourceAccessError,
) -> crate::sandbox::AgentOperationError {
    use crate::sandbox::AgentOperationError;
    match error {
        ResourceAccessError::AccountDeletionInProgress | ResourceAccessError::Access(_) => {
            AgentOperationError::Forbidden
        }
        ResourceAccessError::Store(ResourceAccessStoreError::NotFound) => {
            AgentOperationError::NotFound
        }
        ResourceAccessError::Store(ResourceAccessStoreError::Conflict) => {
            AgentOperationError::Conflict
        }
        ResourceAccessError::Store(ResourceAccessStoreError::Corrupt) => {
            AgentOperationError::Corrupt("resource authorization data is inconsistent".into())
        }
        _ => {
            AgentOperationError::Unavailable("resource authorization could not be verified".into())
        }
    }
}

// formal: open — Match the Agent and both parents, allowing only forward revisions. | Typed resource and profile projections | turn_profile supplies the exact profile relation for both present Agents. Missing Agent or parents reach turn_lineage as absent coordinates. | cma_operation_runner::fenced_timeout::turn_rules::turn_lineage
pub(in crate::sandbox) fn same_ancestry(
    original: &crate::resource_access::ResourceLineage,
    current: &crate::resource_access::ResourceLineage,
) -> bool {
    let profiles = original.agent.as_ref().zip(current.agent.as_ref())
        .is_some_and(|(left, right)| {
            let expected = profile_skills(&left.profile);
            let observed = profile_skills(&right.profile);
            turn_profile(profile_stamp(&left.profile, &expected), profile_stamp(&right.profile, &observed))
        });
    turn_lineage(lineage_stamp(original), lineage_stamp(current), profiles)
}

// formal: no decision — Borrow the exact ordered skills and carry each source tag.
fn profile_skills(profile: &crate::profiles::AgentProfileSnapshot) -> Vec<ProfileSkill<'_>> {
    profile.content.skills.iter().map(|skill| ProfileSkill {
        source: skill.source as u8,
        id: skill.id.as_str(),
        version: skill.version.as_deref(),
    }).collect()
}

// formal: no decision — Borrow the profile header, model, prompt and skill sequence.
fn profile_stamp<'a>(
    profile: &'a crate::profiles::AgentProfileSnapshot,
    skills: &'a [ProfileSkill<'a>],
) -> TurnProfile<'a> {
    TurnProfile {
        id: profile.id.as_str(),
        revision: profile.revision,
        digest: &profile.digest,
        isolated: profile.content.isolated_agent,
        model: profile.content.model.as_deref(),
        effort: profile.content.thinking_effort as u8,
        permission: profile.content.permission_level as u8,
        prompt: &profile.content.system_prompt,
        skills,
    }
}

// formal: no decision — Preserve the subject and the owner class.
fn owner_stamp(owner: &AgentOwner) -> TurnOwner<'_> {
    match owner {
        AgentOwner::Person { subject } => TurnOwner::Person(subject.as_str()),
        AgentOwner::Organization { subject } => TurnOwner::Organization(subject.as_str()),
    }
}

// formal: no decision — Borrow the policy scope and carry its owner and isolation tags.
fn scope_stamp(scope: &crate::resource_access::ResourceScope) -> TurnScope<'_> {
    use crate::resource_access::SharingIsolation;
    TurnScope {
        sandbox: scope.sandbox_id.as_str(),
        agent: scope.agent_id.as_ref().map(|id| id.as_str()),
        owner: owner_stamp(&scope.owner),
        isolated: scope.sharing_isolation == SharingIsolation::IndependentlyIsolated,
    }
}

// formal: no decision — Borrow the retained Agent and parent coordinates when present.
fn lineage_stamp(lineage: &crate::resource_access::ResourceLineage) -> Option<TurnLineage<'_>> {
    let agent = lineage.agent.as_ref()?;
    let workspace = lineage.workspace.as_ref()?;
    let worktree = lineage.worktree.as_ref()?;
    Some(TurnLineage {
        agent: agent.id.as_str(),
        created: &agent.created_at,
        owner: agent.owner.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        workspace: agent.workspace_id.as_str(),
        worktree: agent.worktree_id.as_str(),
        agent_revision: agent.revision,
        workspace_id: workspace.id.as_str(),
        workspace_created: &workspace.created_at,
        workspace_revision: workspace.revision,
        worktree_id: worktree.id.as_str(),
        path: &worktree.path,
        branch: &worktree.branch,
        base: &worktree.base_commit,
        assigned: worktree.agent_id.as_ref().map(|id| id.as_str()),
        worktree_revision: worktree.revision,
    })
}
