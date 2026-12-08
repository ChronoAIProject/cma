use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use crate::ids::{AgentCommandId, AgentResponseId};
use crate::resource_access::{
    AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceAccessService, ResourceCapability, ResourceTarget,
};
use crate::sandbox::{task_acceptance::permits_admission, AgentOperationError};
use crate::AgentId;

use super::*;

pub(super) const IO_BOUND: Duration = Duration::from_secs(15);
const ADMISSION_ATTEMPTS: usize = 3;

#[path = "admission_authority.rs"]
mod authority;
#[path = "admission_direct.rs"]
mod direct;
#[path = "admission_ownership.rs"]
mod ownership;
#[path = "admission_prepare.rs"]
mod prepare;

#[path = "admission_model_credit.rs"]
mod model_credit;
#[path = "admission_recovery.rs"]
mod recovery;
#[path = "admission_refresh.rs"]
mod refresh;

pub use direct::{DirectPersonalAdmission, DirectPersonalRequest};
use refresh::RevisionRefresh;

/// Selected by a trusted interface adapter, separately from client intent.
#[derive(Debug, Clone, Copy)]
pub enum CommandSubmissionSource {
    UserInterface,
    Api,
}

#[derive(Debug, Clone)]
pub struct CommandSubmission {
    pub agent_id: AgentId,
    pub command: AgentCommand,
    pub idempotency_key: String,
    pub expected_agent_revision: Option<u64>,
    pub requested_model: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum CommandAdmissionError {
    #[error(transparent)]
    Access(#[from] ResourceAccessError),
    #[error(transparent)]
    Authority(#[from] CommandAuthorizationError),
    #[error(transparent)]
    Ledger(#[from] CommandLedgerError),
    #[error(transparent)]
    Input(#[from] AgentOperationError),
    #[error("the requested model does not match the current Agent settings")]
    ModelMismatch,
}

#[derive(Clone)]
pub struct AgentCommandService {
    pub(super) store: Arc<dyn AgentCommandStore>,
    pub(super) access: Arc<ResourceAccessService>,
    pub(super) authority: Arc<dyn AgentCommandAdmissionAuthority>,
    task_experience: Arc<crate::sandbox::task_experience::TaskExperiencePolicy>,
    ownership: Option<Arc<crate::agent_ownership::OwnershipCoordinator>>,
    cancel_wake: Option<Arc<tokio::sync::Notify>>,
    model_credit_required: bool,
    model_funding: Option<Arc<crate::sandbox::model_credit::AgentTurnFunding>>,
}

impl AgentCommandService {
    pub fn new(
        store: Arc<dyn AgentCommandStore>,
        access: Arc<ResourceAccessService>,
        authority: Arc<dyn AgentCommandAdmissionAuthority>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            access,
            authority,
            task_experience: Default::default(),
            ownership: None,
            cancel_wake: None,
            model_credit_required: false,
            model_funding: None,
        })
    }

    pub fn task_experience_policy(
        &self,
    ) -> Arc<crate::sandbox::task_experience::TaskExperiencePolicy> {
        self.task_experience.clone()
    }

    pub fn with_cancel_wake(self: Arc<Self>, wake: Option<Arc<tokio::sync::Notify>>) -> Arc<Self> {
        let mut service = Self::clone(&self);
        service.cancel_wake = wake;
        Arc::new(service)
    }

    pub(super) async fn notify_new_cancel(
        &self,
        envelope: &AgentCommandEnvelope,
        committed: &AdmittedAgentCommand,
    ) {
        let (Some(wake), Some(ownership)) = (&self.cancel_wake, &self.ownership) else {
            return;
        };
        // Each admission attempt generates a distinct ID. A confirmed replay
        // carries the original ID, including recovery after an unknown commit.
        if envelope.command == AgentCommand::Interrupt
            && envelope.command_id == committed.receipt.envelope.command_id
            && ownership
                .local(&envelope.agent_id)
                .await
                .is_some_and(|authority| ownership.is_ready() && authority.is_current())
        {
            wake.notify_one();
        }
    }

    /// Current access and durable credential custody precede reservation. No
    /// runtime or lifecycle work occurs in this service; acceptance means the
    /// receipt is durable and the worker can independently revalidate execution.
    pub async fn admit(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        self.admit_inner(context, credential, source, submission, None, None)
            .await
    }

    /// Admit with a caller's captured Sandbox operation fence. Every retry
    /// uses the original observation, including an observed absence of a lease.
    pub async fn admit_at_sandbox_fence(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        expected_fence: Option<u64>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        self.admit_inner(
            context,
            credential,
            source,
            submission,
            None,
            expected_fence,
        )
        .await
    }

    /// Fence an interface's independent input-policy observation at reservation.
    pub async fn admit_at_binding_revision(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        binding_revision: Option<u64>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        self.admit_inner(
            context,
            credential,
            source,
            submission,
            Some(binding_revision),
            None,
        )
        .await
    }

    /// Admit using an authorization snapshot already obtained in the same
    /// request. The reservation transaction still fences Agent, Sandbox, and
    /// policy revisions, and a final fence still precedes returning acceptance.
    pub async fn admit_authorized(
        &self,
        authorized: AuthorizedResource,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        lookup_first: bool,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare_authorized(
                authorized,
                context,
                credential,
                source,
                submission.clone(),
                false,
            )
            .await?;
        self.admit_prepared(
            authorized,
            request,
            context,
            credential,
            submission,
            AdmitOptions {
                source,
                binding_policy: None,
                sandbox_fence: None,
                lookup_first,
            },
        )
        .await
    }

    async fn admit_inner(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
        binding_policy: Option<Option<u64>>,
        sandbox_fence: Option<u64>,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare(context, credential, source, submission.clone())
            .await?;
        self.admit_prepared(
            authorized,
            request,
            context,
            credential,
            submission,
            AdmitOptions {
                source,
                binding_policy,
                sandbox_fence,
                lookup_first: false,
            },
        )
        .await
    }

    async fn admit_prepared(
        &self,
        mut authorized: AuthorizedResource,
        mut request: CommandReservation,
        context: &CallerContext,
        credential: &str,
        submission: CommandSubmission,
        options: AdmitOptions,
    ) -> Result<CommandStatusView, CommandAdmissionError> {
        let AdmitOptions {
            source,
            binding_policy,
            sandbox_fence,
            lookup_first,
        } = options;
        if binding_policy.is_some_and(|revision| match revision {
            Some(revision) => request
                .binding
                .as_ref()
                .is_none_or(|proof| proof.binding.revision != revision),
            None => {
                request.envelope.command.external_event().is_some()
                    && request.binding.as_ref().is_some_and(|proof| {
                        proof.binding.profile.verified_sender_context_enabled()
                    })
            }
        }) {
            return Err(CommandLedgerError::Conflict.into());
        }
        let target = ResourceTarget::Agent {
            agent_id: request.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.envelope.command);
        let requires_funding = self
            .require_model_credit(&request.envelope.command)
            .is_err();
        let policy_refused = (AnswerContext::from_command(&request.envelope.command)?.is_some()
            && !self.task_experience.allows(&context.caller.subject,
                crate::sandbox::task_experience::TaskExperienceCapability::SuggestedFollowupAdmission))
            || !permits_admission(&self.task_experience, context, &request.envelope);
        if requires_funding || policy_refused || lookup_first {
            let existing = self
                .with_authority_bound(
                    &authorized,
                    capability,
                    self.store
                        .get_admitted_command(&request.scope(), &request.key_sha256),
                )
                .await;
            self.fence(&authorized, &target, capability).await?;
            let existing = existing??;
            let matched = if lookup_first && !(requires_funding || policy_refused) {
                existing.filter(|record| {
                    record.receipt.envelope.source.kind == request.envelope.source.kind
                })
            } else {
                existing
            };
            if let Some(record) = matched {
                let CommandReservationResult::Existing(record) = request.replay(record)? else {
                    return Err(CommandLedgerError::Corrupt.into());
                };
                return Ok(CommandStatusView::from_record(&record));
            }
            if policy_refused {
                return Err(ResourceAccessError::Access(AccessError::Forbidden).into());
            }
        }
        let expected = request.clone();
        let refresh =
            RevisionRefresh::capture(&authorized, &submission, &request, binding_policy.is_none());
        let retry_deadline = request
            .authority_deadline
            .map_or(tokio::time::Instant::now() + IO_BOUND, |deadline| {
                deadline.min(tokio::time::Instant::now() + IO_BOUND)
            });
        let mut deferred_refusal = self.model_credit_refusal();
        let result = async {
            for attempt in 0..ADMISSION_ATTEMPTS {
                let may_refresh = refresh.enabled() && attempt + 1 < ADMISSION_ATTEMPTS;
                let mut result = self
                    .reserve_with_model_credit(
                        &authorized,
                        &target,
                        request,
                        model_credit::ReservationPolicy {
                            requires_funding,
                            may_refresh,
                            sandbox_fence,
                        },
                        &mut deferred_refusal,
                    )
                    .await?;
                if matches!(result, Err(CommandLedgerError::KnownAborted)) && may_refresh {
                    // The store reports an uncertain commit as Unavailable.
                    // Refresh only after an acknowledged transaction abort.
                    expected.require_current_authority()?;
                    let (fresh_authorized, mut fresh) = tokio::time::timeout_at(
                        retry_deadline,
                        Box::pin(self.prepare(context, credential, source, submission.clone())),
                    )
                    .await
                    .map_err(|_| CommandLedgerError::Unavailable)??;
                    let decision = Box::pin(self.prepare_refresh(
                        &expected,
                        refresh,
                        &authorized,
                        (&fresh_authorized, &mut fresh),
                        retry_deadline,
                    ))
                    .await;
                    match decision {
                        Ok(recovery::RefreshDecision::Retry) => {
                            tracing::info!(agent_hash = %expected.admission_agent_hash(), attempt = attempt + 2,
                                reason = refresh.code(), "Refreshing uncommitted command admission");
                            authorized = fresh_authorized;
                            request = fresh;
                            continue;
                        }
                        Ok(recovery::RefreshDecision::RecoverTerminal) => {
                            authorized = fresh_authorized;
                            result = Err(CommandLedgerError::Conflict);
                        }
                        Ok(recovery::RefreshDecision::Conflict) => {
                            return Err(CommandLedgerError::Conflict.into());
                        }
                        Err(CommandAdmissionError::Ledger(CommandLedgerError::Unavailable)) => {
                            authorized = fresh_authorized;
                            result = Err(CommandLedgerError::Unavailable);
                        }
                        Err(error) => return Err(error),
                    }
                }
                let result = if recovery::can_recover_terminal(source, binding_policy, &expected) {
                    Box::pin(self.recover_terminal_on_conflict(
                        &authorized,
                        &target,
                        &expected,
                        retry_deadline,
                        result,
                    ))
                    .await?
                } else {
                    result
                };
                let record = match result? {
                    CommandReservationResult::Created(record)
                    | CommandReservationResult::Existing(record) => *record,
                };
                let CommandReservationResult::Existing(record) = expected.replay(record)? else {
                    return Err(CommandLedgerError::Corrupt.into());
                };
                self.notify_new_cancel(&expected.envelope, &record).await;
                return Ok(CommandStatusView::from_record(&record));
            }
            Err(CommandLedgerError::Conflict.into())
        }
        .await;
        deferred_refusal.settle().await?;
        result
    }

    /// Recover only an already admitted exact request under fresh mutation
    /// authority. This never reserves a key or creates work for an ambiguous
    /// pre-migration operation whose execution may have happened elsewhere.
    pub async fn lookup_admitted(
        &self,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare(context, credential, source, submission)
            .await?;
        self.lookup_prepared(&authorized, &request).await
    }

    /// Recover an already admitted exact request reusing the live authorization
    /// snapshot captured earlier in the same request.
    pub async fn lookup_admitted_authorized(
        &self,
        authorized: AuthorizedResource,
        context: &CallerContext,
        credential: &str,
        source: CommandSubmissionSource,
        submission: CommandSubmission,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let (authorized, request) = self
            .prepare_authorized(authorized, context, credential, source, submission, false)
            .await?;
        self.lookup_prepared(&authorized, &request).await
    }

    async fn lookup_prepared(
        &self,
        authorized: &AuthorizedResource,
        request: &CommandReservation,
    ) -> Result<Option<CommandStatusView>, CommandAdmissionError> {
        let target = ResourceTarget::Agent {
            agent_id: request.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.envelope.command);
        let Some(record) = self
            .read_admitted(authorized, &target, capability, request)
            .await?
        else {
            return Ok(None);
        };
        let CommandReservationResult::Existing(record) = request.replay(record)? else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Ok(Some(CommandStatusView::from_record(&record)))
    }
}

struct AdmitOptions {
    source: CommandSubmissionSource,
    binding_policy: Option<Option<u64>>,
    sandbox_fence: Option<u64>,
    lookup_first: bool,
}

pub(super) async fn bounded<T>(
    work: impl std::future::Future<Output = T>,
) -> Result<T, CommandAdmissionError> {
    tokio::time::timeout(IO_BOUND, work)
        .await
        .map_err(|_| CommandLedgerError::Unavailable.into())
}

pub(super) fn command_capability(command: &AgentCommand) -> ResourceCapability {
    match command {
        AgentCommand::Message { .. } => ResourceCapability::Interact,
        AgentCommand::Steer { .. } | AgentCommand::Interrupt => ResourceCapability::OperateAgent,
        AgentCommand::AnswerApproval { .. } => ResourceCapability::ResolveApproval,
    }
}
