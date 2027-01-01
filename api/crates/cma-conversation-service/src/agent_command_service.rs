//! Admission, control and reading of Agent commands under live authority.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use cma_core_store::agent_command_store::{
    AgentCommandStore, DirectPersonalCommandOutcome, DirectPersonalCommandRequest,
};
use layer2_core::{
    ids::{AgentCommandId, AgentResponseId},
    resource_access::{
        AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
        ResourceAccessService, ResourceCapability, ResourceTarget,
    },
    sandbox::{
        agent_io::*, task_acceptance::permits_admission,
        task_experience::TaskExperienceCapability::SuggestedFollowupAdmission, AgentOperationError,
        ApprovalOriginError,
    },
    AgentId,
};

pub mod admission_rules;
mod authority;
#[cfg(test)]
mod binding_tests;
pub mod caller_rules;
mod control_admission;
mod control_observation;
mod control_receipt;
pub mod control_rules;
pub mod credit_rules;
mod direct;
pub mod event_context_rules;
mod external_continuation;
mod external_event_read;
mod guild_launch;
mod interruption;
mod message_replay_binding;
mod model_credit;
mod ownership;
mod prepare;
pub mod queue_rules;
mod queued_cancellation;
mod queued_cancellation_observation;
mod queued_input;
mod queued_interrupt;
pub mod reading_rules;
mod record;
mod recovery;
mod refresh;
pub mod refresh_rules;
mod replay_binding;
pub mod replay_rules;
mod response_read;
mod retained_input;
mod review;
mod status;
mod targeted_control;
#[cfg(test)]
pub(crate) mod test_support;

pub use control_admission::TargetedControlError;
pub use control_observation::{ResponseControlObservation, ResponseControlRuntimeSupport};
pub use direct::{DirectPersonalAdmission, DirectPersonalRequest};
pub use external_event_read::ExternalContextObservation;
pub use queued_cancellation::QueuedCancellationError;
use refresh::RevisionRefresh;
pub use response_read::ObservedResponseReadError;
pub use review::CommandReview;

use admission_rules::{
    first_lookup, may_refresh, new_stop, pinned_binding, repeats_admission, task_refused,
    wakes_worker, FirstLookup, RefreshDecision,
};
use caller_rules::same_interface;
use record::{binding_revision, earlier, interface, store_end, work};

const IO_BOUND: Duration = Duration::from_secs(15);
const ADMISSION_ATTEMPTS: usize = 3;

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

impl From<ApprovalOriginError> for CommandAdmissionError {
    // formal: no decision — Carry the error under its own name.
    fn from(error: ApprovalOriginError) -> Self {
        match error {
            ApprovalOriginError::Access(error) => Self::Access(error),
            ApprovalOriginError::Ledger(error) => Self::Ledger(error),
        }
    }
}

#[derive(Clone)]
pub struct AgentCommandService {
    store: Arc<dyn AgentCommandStore>,
    access: Arc<ResourceAccessService>,
    authority: Arc<dyn AgentCommandAdmissionAuthority>,
    task_experience: Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>,
    ownership: Option<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    cancel_wake: Option<Arc<tokio::sync::Notify>>,
    model_credit_required: bool,
    model_funding: Option<Arc<layer2_core::sandbox::model_credit::AgentTurnFunding>>,
}

impl AgentCommandService {
    // formal: no decision — Build a service without an owner, a wake and a funding service.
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

    // formal: no decision — Share the configured policy.
    pub fn task_experience_policy(
        &self,
    ) -> Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy> {
        self.task_experience.clone()
    }

    // formal: no decision — Copy the service with the wake of its worker.
    pub fn with_cancel_wake(self: Arc<Self>, wake: Option<Arc<tokio::sync::Notify>>) -> Arc<Self> {
        let mut service = Self::clone(&self);
        service.cancel_wake = wake;
        Arc::new(service)
    }

    // formal: core — Wake the worker for a new Stop. | OwnershipCoordinator and Tokio Notify | A replay names the first Stop, which has already woken it. Without a wake or an owner nothing is sent. Also decided by agent_command_service::admission_rules::wakes_worker. | agent_command_service::admission_rules::new_stop
    async fn notify_new_cancel(
        &self,
        envelope: &AgentCommandEnvelope,
        committed: &AdmittedAgentCommand,
    ) {
        let (Some(wake), Some(ownership)) = (&self.cancel_wake, &self.ownership) else {
            return;
        };
        // Each admission attempt generates a distinct ID. A confirmed replay
        // carries the original ID, including recovery after an unknown commit.
        if !new_stop(
            work(&envelope.command),
            envelope.command_id.as_str(),
            committed.receipt.envelope.command_id.as_str(),
        ) {
            return;
        }
        let Some(authority) = ownership.local(&envelope.agent_id).await else {
            return;
        };
        if wakes_worker(ownership.is_ready(), authority.is_current()) {
            wake.notify_one();
        }
    }

    /// Current access and durable credential custody precede reservation. No
    /// runtime or lifecycle work occurs in this service; acceptance means the
    /// receipt is durable and the worker can independently revalidate execution.
    // formal: no decision — Admit without an observed policy or fence.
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
    // formal: no decision — Admit with the fence that the caller observed.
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
    // formal: no decision — Admit with the binding revision that the caller observed.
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
    // formal: no decision — Prepare under the given authority, then admit without a second decision.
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

    // formal: no decision — Prepare the command, then admit it with the given observations.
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

    // formal: core — Admit one prepared command at most once. | ResourceAccessService and AgentCommandStore | The pinned binding is compared first. An earlier receipt is read and fenced before a refusal is reported. Only a known abort repeats the attempt, and a refused hold is settled before any answer leaves. Also decided by agent_command_service::admission_rules::pinned_binding, agent_command_service::admission_rules::task_refused, agent_command_service::admission_rules::first_lookup, agent_command_service::caller_rules::same_interface, agent_command_service::admission_rules::may_refresh, agent_command_service::caller_rules::first_end. | agent_command_service::admission_rules::repeats_admission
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
        if !pinned_binding(
            binding_policy,
            binding_revision(request.binding.as_ref()),
            request.envelope.command.external_event().is_some(),
            request
                .binding
                .as_ref()
                .is_some_and(|proof| proof.binding.profile.verified_sender_context_enabled()),
        ) {
            return Err(CommandLedgerError::Conflict.into());
        }
        let target = ResourceTarget::Agent {
            agent_id: request.envelope.agent_id.clone(),
        };
        let capability = command_capability(&request.envelope.command);
        let requires_funding = self
            .require_model_credit(&request.envelope.command)
            .is_err();
        let policy_refused = task_refused(
            AnswerContext::from_command(&request.envelope.command)?.is_some(),
            self.task_experience
                .allows(&context.caller.subject, SuggestedFollowupAdmission),
            permits_admission(&self.task_experience, context, &request.envelope),
        );
        let lookup = first_lookup(requires_funding, policy_refused, lookup_first);
        if lookup != FirstLookup::Skip {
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
            let matched = if lookup == FirstLookup::SameInterface {
                existing.filter(|record| {
                    same_interface(
                        interface(record.receipt.envelope.source.kind),
                        interface(request.envelope.source.kind),
                    )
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
        let refresh = RevisionRefresh::capture(&authorized, &submission, &request, binding_policy);
        let io_end = tokio::time::Instant::now() + IO_BOUND;
        let retry_deadline = earlier(request.authority_deadline, Some(io_end)).unwrap_or(io_end);
        let mut deferred_refusal = self.model_credit_refusal();
        let result = async {
            for attempt in 0..ADMISSION_ATTEMPTS {
                let may_refresh = may_refresh(refresh.named(), attempt, ADMISSION_ATTEMPTS);
                let retained_append = refresh.retained_append(&authorized, &request);
                let mut result = self
                    .reserve_with_model_credit(
                        &authorized,
                        &target,
                        request,
                        model_credit::ReservationPolicy {
                            requires_funding,
                            may_refresh,
                            sandbox_fence,
                            retained_append,
                            guild_launch: None,
                        },
                        &mut deferred_refusal,
                    )
                    .await?;
                if repeats_admission(store_end(&result), may_refresh) {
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
                        Ok(RefreshDecision::Retry) => {
                            tracing::info!(agent_hash = %expected.admission_agent_hash(), attempt = attempt + 2,
                                reason = refresh.code(), "Refreshing uncommitted command admission");
                            authorized = fresh_authorized;
                            request = fresh;
                            continue;
                        }
                        Ok(RefreshDecision::RecoverTerminal) => {
                            authorized = fresh_authorized;
                            result = Err(CommandLedgerError::Conflict);
                        }
                        Ok(RefreshDecision::Conflict) => {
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

    /// Recover an already admitted exact request reusing the live authorization
    /// snapshot captured earlier in the same request.
    // formal: no decision — Prepare under the given authority and look for the receipt of the same key.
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
        self.lookup_prepared(&authorized, &request, None).await
    }
}

struct AdmitOptions {
    source: CommandSubmissionSource,
    binding_policy: Option<Option<u64>>,
    sandbox_fence: Option<u64>,
    lookup_first: bool,
}

// formal: no decision — Wait for the work within its bound and report the end of the bound as unavailable.
async fn bounded<T>(
    work: impl std::future::Future<Output = T>,
) -> Result<T, CommandAdmissionError> {
    tokio::time::timeout(IO_BOUND, work)
        .await
        .map_err(|_| CommandLedgerError::Unavailable.into())
}
