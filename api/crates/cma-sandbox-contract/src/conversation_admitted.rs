use super::*;
use crate::ingress_budget::{
    sizing, AdmissionRefusal, AdmittedError, AdmittedWatchReceiver, AdmittedWatchSender,
    AllocationPlan, IngressClass, IngressOwnershipPolicy, IngressWorkScope, OwnedWork, SharedOwned,
};

#[path = "conversation_admitted_support.rs"]
mod support;
pub use support::AdmittedConversationSettingsSupport;

#[derive(Clone, Debug)]
pub enum AdmittedConversationSendOutcome {
    PreWriteFailure(AdmittedError),
    WriteConfirmed,
    Ambiguous(AdmittedError),
}

#[derive(Clone)]
pub struct AdmittedConversationInputSender {
    inner: mpsc::Sender<AdmittedInput>,
    cancelled: AdmittedWatchSender<bool>,
    progress: Option<AdmittedWatchReceiver<u64>>,
    history: Option<AdmittedWatchReceiver<Option<tokio::time::Instant>>>,
    policy: IngressOwnershipPolicy,
    storage: IngressWorkScope,
    settings_support: Option<support::SettingsSupport>,
    restored_choices: crate::RetainedChoiceRestore,
}

pub struct AdmittedConversationInputReceiver {
    pending: mpsc::Receiver<AdmittedInput>,
    cancelled: AdmittedWatchReceiver<bool>,
    policy: IngressOwnershipPolicy,
    _storage: IngressWorkScope,
}

struct AdmittedInput {
    input: Option<OwnedWork<ConversationInput>>,
    guard: Option<Arc<dyn ConversationInputGuard>>,
    expires_at: Instant,
    state: SharedOwned<AtomicU8>,
    delivered: Option<oneshot::Sender<AdmittedConversationSendOutcome>>,
    _storage: IngressWorkScope,
    _input_storage: IngressWorkScope,
}

impl AdmittedInput {
    fn finish(mut self, outcome: AdmittedConversationSendOutcome) {
        let _ = self.delivered.take().expect("one delivery").send(outcome);
    }
}

struct PendingReply {
    receiver: oneshot::Receiver<AdmittedConversationSendOutcome>,
    _storage: IngressWorkScope,
}

impl Future for PendingReply {
    type Output = Result<AdmittedConversationSendOutcome, oneshot::error::RecvError>;
    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        std::pin::Pin::new(&mut self.receiver).poll(cx)
    }
}

struct CancelOnDrop {
    cancelled: AdmittedWatchSender<bool>,
    state: SharedOwned<AtomicU8>,
    armed: bool,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed && !cancel_pending(&self.state) {
            self.cancelled.send_replace(true);
        }
    }
}

impl std::fmt::Debug for AdmittedConversationInputSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdmittedConversationInputSender")
            .field("closed", &self.inner.is_closed())
            .field("capacity", &self.inner.capacity())
            .finish()
    }
}

impl AdmittedConversationInputSender {
    /// Admit inputs with this policy so they retain the channel's attachment.
    pub fn policy(&self) -> &IngressOwnershipPolicy {
        &self.policy
    }

    /// The receiver's driver is returned explicitly; its executor allocation
    /// belongs to the caller's separately admitted task plan.
    pub fn channel(
        capacity: usize,
        policy: IngressOwnershipPolicy,
    ) -> Result<(Self, AdmittedConversationInputReceiver), AdmissionRefusal> {
        if capacity == 0 {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "input queue capacity",
            });
        }
        let storage = IngressWorkScope::new(policy.admit(
            IngressClass::Data,
            AllocationPlan::checked(
                "input queue storage",
                &[
                    sizing::channel_bytes_checked::<AdmittedInput>(capacity, capacity)?,
                    sizing::shared_owner_bytes::<()>(),
                ],
            )?,
        )?);
        let (cancelled, cancellation) =
            AdmittedWatchSender::channel(&policy, IngressClass::Data, false)?;
        let (inner, pending) = mpsc::channel(capacity);
        Ok((
            Self {
                inner,
                cancelled,
                policy: policy.clone(),
                storage: storage.clone(),
                progress: None,
                history: None,
                settings_support: None,
                restored_choices: crate::RetainedChoiceRestore::NotAttempted,
            },
            AdmittedConversationInputReceiver {
                pending,
                cancelled: cancellation,
                policy,
                _storage: storage,
            },
        ))
    }

    /// Watch values remain live. Each send observes the current version, just
    /// like a fresh subscription, without exporting a raw receiver.
    // formal: core — Require the actual admitted watches to have the right shape and sender owner. | Counted watch owners | Check both shapes before reading either owner, then check progress before history. | conversation_delivery_rules::watch_observation_allowed
    pub fn with_observation(
        mut self,
        observation: DeliveryObservation,
    ) -> Result<Self, AdmissionRefusal> {
        let progress = observation.admitted_progress();
        let history = observation.admitted_history();
        let has_progress = observation.progress.is_some();
        let has_history = observation.history.is_some();
        if !crate::conversation_delivery_rules::watch_observation_allowed(
            has_progress,
            has_history,
            progress.is_some(),
            history.is_some(),
            || {
                crate::conversation_delivery_rules::watch_allowed(
                    has_progress,
                    progress.as_ref().map(|value| value.belongs_to(&self.policy)),
                )
            },
            || {
                crate::conversation_delivery_rules::watch_allowed(
                    has_history,
                    history.as_ref().map(|value| value.belongs_to(&self.policy)),
                )
            },
        ) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "input observation ownership",
            });
        }
        self.progress = progress;
        self.history = history;
        Ok(self)
    }

    pub async fn send_classified(
        &self,
        input: OwnedWork<ConversationInput>,
    ) -> AdmittedConversationSendOutcome {
        self.send_inner(input, None).await
    }

    pub async fn send_guarded(
        &self,
        input: OwnedWork<ConversationInput>,
        guard: Arc<dyn ConversationInputGuard>,
    ) -> AdmittedConversationSendOutcome {
        self.send_inner(input, Some(guard)).await
    }

    // formal: no decision — Carry the acknowledged session restore result.
    pub fn with_restored_choices(mut self, restored: crate::RetainedChoiceRestore) -> Self {
        self.restored_choices = restored;
        self
    }

    // formal: no decision — Read the attachment's restore result.
    pub fn restored_choices(&self) -> crate::RetainedChoiceRestore {
        self.restored_choices
    }

    /// Confirm deferred permission through this attachment's ordered writer.
    // formal: core — Require the recorded permission before a prompt can begin. | prompt_permission::settled_prompt_attempt
    pub async fn confirm_permission(&self, guard: Arc<dyn ConversationInputGuard>) -> PromptAttempt {
        self.settle_permission(Some(guard)).await.0
    }

    // formal: core — Require confirmation on the original attachment before beginning either prompt form. | Counted source query and Tokio ordered writer | Keep any pre-write refusal and start the prompt's clock only after permission settles. | prompt_permission::settled_prompt_attempt
    async fn send_inner(
        &self,
        input: OwnedWork<ConversationInput>,
        guard: Option<Arc<dyn ConversationInputGuard>>,
    ) -> AdmittedConversationSendOutcome {
        use AdmittedConversationSendOutcome::PreWriteFailure;
        if !input.belongs_to(&self.policy) {
            return PreWriteFailure(
                AdmissionRefusal::InvalidPlan {
                    phase: "input ownership",
                }
                .into(),
            );
        }
        if matches!(
            &*input,
            ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
        ) {
            let (attempt, refusal) = self.settle_permission(guard.clone()).await;
            if attempt == PromptAttempt::NotWritten {
                return PreWriteFailure(refusal.unwrap_or_else(|| self.unconfirmed_permission()));
            }
        }
        let deadline = delivery_deadline(&input);
        self.deliver(input, guard, None, deadline).await
    }

    // formal: core — Use the actual source report and confirmation write to settle permission. | Counted query and Tokio timeout | Pass the owned report through permission_step, using the same initial clock and original guard for confirmation. | prompt_permission::settled_prompt_attempt
    async fn settle_permission(
        &self,
        guard: Option<Arc<dyn ConversationInputGuard>>,
    ) -> (PromptAttempt, Option<AdmittedError>) {
        let started = Instant::now();
        let deadline = delivery_deadline(&ConversationInput::ConfirmPermission);
        let (open, report_refusal) = match &self.settings_support {
            Some(support) => match support.attach_permission_open(&self.policy) {
                Ok(None) => (Some(false), None),
                Ok(Some(operation)) if operation.shares_custody_domain(&self.policy) => {
                    match tokio::time::timeout_at(started + deadline, operation).await {
                        Ok(Ok(report)) if report.shares_custody_domain(&self.policy) => {
                            (Some(*report), None)
                        }
                        Ok(Err(error)) if self.owns_permission_error(&error) => (None, Some(error)),
                        Ok(_) => (None, Some(permission_observation_ownership())),
                        Err(_) => (None, None),
                    }
                }
                Err(error) if self.owns_permission_error(&error) => (None, Some(error)),
                Ok(Some(_)) | Err(_) => (None, Some(permission_observation_ownership())),
            },
            None => (None, None),
        };
        let step = permission_step(self.settings_support.is_some(), open);
        let (write, refusal) = if step == PermissionStep::Confirm {
            match self.deliver_permission(guard, started, deadline).await {
                AdmittedConversationSendOutcome::WriteConfirmed => {
                    (PermissionWrite::Acknowledged, None)
                }
                AdmittedConversationSendOutcome::PreWriteFailure(error) => {
                    (PermissionWrite::Refused, Some(error))
                }
                AdmittedConversationSendOutcome::Ambiguous(_) => {
                    (PermissionWrite::Unanswered, None)
                }
            }
        } else {
            (PermissionWrite::NotTried, report_refusal)
        };
        (settled_prompt_attempt(step, write), refusal)
    }

    // formal: core — Keep static errors or errors from the exact original observation owner. | Counted errors | Observe the original dynamic owner when it exists. | ingress_budget::admitted_error::AdmittedError::owner
    fn owns_permission_error(&self, error: &AdmittedError) -> bool {
        error
            .owner()
            .is_none_or(|owner| owner.shares_custody_domain(&self.policy))
    }

    // formal: core — Reserve the actual confirmation frame scope before enqueueing. | Tokio semaphore and ordered writer | Keep its pre-write refusal through the same delivery path. | ingress_budget::sizing_rules::allocation_total
    async fn deliver_permission(
        &self,
        guard: Option<Arc<dyn ConversationInputGuard>>,
        started: Instant,
        deadline: Duration,
    ) -> AdmittedConversationSendOutcome {
        let plan = AllocationPlan::checked(
            "permission confirmation scope",
            &[sizing::shared_owner_bytes::<()>()],
        );
        let storage = match plan.and_then(|plan| self.policy.admit(IngressClass::Data, plan)) {
            Ok(storage) => IngressWorkScope::new(storage),
            Err(error) => return AdmittedConversationSendOutcome::PreWriteFailure(error.into()),
        };
        let input = storage.initialize_owned(|| ConversationInput::ConfirmPermission);
        self.deliver(input, guard, Some(started), deadline).await
    }

    // formal: core — Keep the original prompt-not-written diagnostic in its own admitted owner. | Tokio semaphore and Arc allocation | An admission refusal remains a pre-write refusal. | ingress_budget::sizing_rules::allocation_total
    fn unconfirmed_permission(&self) -> AdmittedError {
        let plan = AllocationPlan::checked(
            "unconfirmed permission diagnostic",
            &[
                sizing::shared_owner_bytes::<AdapterError>(),
                PERMISSION_UNCONFIRMED.len(),
            ],
        );
        match plan.and_then(|plan| self.policy.admit(IngressClass::Data, plan)) {
            Ok(storage) => storage
                .initialize(|| AdapterError::PromptNotWritten(PERMISSION_UNCONFIRMED.into()))
                .into(),
            Err(error) => error.into(),
        }
    }

    // formal: core — Admit the original delivery metadata and keep the writer's classified outcome. | Tokio ordered queue and receipt | Preserve custody and the supplied clock across enqueue, expiry and receipt. | ingress_budget::sizing_rules::allocation_total
    async fn deliver(
        &self,
        input: OwnedWork<ConversationInput>,
        guard: Option<Arc<dyn ConversationInputGuard>>,
        started: Option<Instant>,
        deadline: Duration,
    ) -> AdmittedConversationSendOutcome {
        use AdmittedConversationSendOutcome::{Ambiguous, PreWriteFailure};
        let refreshing = matches!(&*input, ConversationInput::RefreshContext { .. });
        let observe = refreshing || matches!(&*input, ConversationInput::Configure { .. });
        let class = if matches!(
            &*input,
            ConversationInput::PermissionAnswer { .. } | ConversationInput::Cancel
        ) {
            IngressClass::Control
        } else {
            IngressClass::Data
        };
        let plan = AllocationPlan::checked(
            "input delivery metadata",
            &[
                // Tokio 1.53.3 oneshot Inner: state, value, two waker cells and Arc.
                size_of::<Option<AdmittedConversationSendOutcome>>() + 12 * size_of::<usize>(),
                sizing::shared_owner_bytes::<AtomicU8>(),
            ],
        )
        .expect("fixed input metadata layout");
        let storage = match self.policy.admit(class, plan) {
            Ok(storage) => IngressWorkScope::new(storage),
            Err(error) => return PreWriteFailure(error.into()),
        };
        let state = storage.initialize(|| AtomicU8::new(PENDING));
        let (delivered, receiver) = oneshot::channel();
        let receipt = PendingReply {
            receiver,
            _storage: storage.clone(),
        };
        let started = started.unwrap_or_else(Instant::now);
        let pending = AdmittedInput {
            _input_storage: input.work_scope().expect("validated input ownership"),
            input: Some(input),
            guard,
            expires_at: started + deadline,
            state: state.clone(),
            delivered: Some(delivered),
            _storage: storage,
        };
        let progress = observe
            .then(|| {
                self.progress
                    .as_ref()
                    .map(AdmittedWatchReceiver::observe_current)
            })
            .flatten();
        let history = observe
            .then(|| {
                self.history
                    .as_ref()
                    .map(AdmittedWatchReceiver::observe_current)
            })
            .flatten();
        let observation = DeliveryObservation::admitted(progress, history);
        if let Err(error) = self.inner.try_send(pending) {
            return PreWriteFailure(AdmittedError::Unavailable(match error {
                mpsc::error::TrySendError::Full(_) => {
                    "the conversation input queue is not being consumed"
                }
                mpsc::error::TrySendError::Closed(_) => "the conversation input task has ended",
            }));
        }
        let mut abort = CancelOnDrop {
            cancelled: self.cancelled.clone(),
            state: state.clone(),
            armed: true,
        };
        let outcome = receive_delivery(
            receipt,
            observation.progress,
            observation.history,
            &state,
            deadline,
            refreshing,
            started,
        )
        .await
        .unwrap_or_else(|detail| {
            let error = AdmittedError::Unavailable(detail);
            if cancel_pending(&state) {
                PreWriteFailure(error)
            } else {
                Ambiguous(error)
            }
        });
        if matches!(outcome, Ambiguous(_)) {
            self.cancelled.send_replace(true);
        }
        abort.armed = false;
        outcome
    }

    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }
    pub fn requested_queue_bytes(&self) -> usize {
        self.storage.requested_bytes()
    }
}

// formal: no decision — Return the fixed refusal for a foreign permission observation.
fn permission_observation_ownership() -> AdmittedError {
    AdmissionRefusal::InvalidPlan {
        phase: "permission observation ownership",
    }
    .into()
}

#[derive(Debug)]
pub struct AdmittedConversationChannel {
    input: AdmittedConversationInputSender,
    conversation_id: SharedOwned<String>,
}

impl AdmittedConversationChannel {
    pub fn new(
        input: AdmittedConversationInputSender,
        conversation_id: SharedOwned<String>,
    ) -> Result<Self, AdmissionRefusal> {
        if !conversation_id.belongs_to(&input.policy) {
            return Err(AdmissionRefusal::InvalidPlan {
                phase: "conversation identity ownership",
            });
        }
        Ok(Self {
            input,
            conversation_id,
        })
    }

    pub fn input(&self) -> &AdmittedConversationInputSender {
        &self.input
    }
    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }
    pub fn identity(&self) -> &SharedOwned<String> {
        &self.conversation_id
    }
}

#[path = "conversation_admitted_driver.rs"]
mod driver;

#[cfg(test)]
#[path = "conversation_admitted_tests.rs"]
mod tests;
