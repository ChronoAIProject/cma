use std::future::Future;
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;

use crate::conversation_delivery_rules::{delivery_route, DeliveryRoute, HandlerResult};
use crate::ingress_budget::{observation::DeliveryWatchReceiver, DeliveryObservation};
use crate::prompt_permission::{
    delivery_seconds, permission_step, settled_prompt_attempt, PermissionStep, PermissionWrite,
    PromptAttempt,
};
use crate::{AdapterError, ConversationInput};

#[path = "conversation_admitted.rs"]
pub mod admitted;

pub const RETAINED_HISTORY_IDLE_DEADLINE: Duration = Duration::from_secs(5 * 60);
const CONTEXT_DELIVERY_LIMIT: Duration = Duration::from_secs(120);

struct PendingInput {
    input: ConversationInput,
    guard: Option<Arc<dyn ConversationInputGuard>>,
    expires_at: Instant,
    state: Arc<AtomicU8>,
    delivered: oneshot::Sender<ConversationSendOutcome>,
}

const PENDING: u8 = 0;
const WRITING: u8 = 1;
const CANCELLED: u8 = 2;
const DELIVERY_EXPIRED: &str = "the conversation input task did not deliver the operation";
const PERMISSION_UNCONFIRMED: &str = "retained Agent permission could not be confirmed";

// formal: core — Use the extended deadline for the original configuration, confirmation, context and steer frames. | prompt_permission::delivery_seconds
fn delivery_deadline(input: &ConversationInput) -> Duration {
    use ConversationInput::{Configure, ConfirmPermission, RefreshContext, Steer};
    let extended = matches!(input, Configure { .. } | ConfirmPermission | RefreshContext { .. } | Steer(_));
    Duration::from_secs(delivery_seconds(extended))
}

// A sender may be suspended past its deadline. The ordered writer must release
// a waiting guard independently and check the time again just before writing.
async fn begin_write<T, E>(
    delivered: &mut oneshot::Sender<T>,
    state: &AtomicU8,
    expires_at: Instant,
    check: Option<impl Future<Output = Result<(), E>>>,
    expired: impl FnOnce() -> E,
) -> Result<bool, E> {
    if delivered.is_closed() || state.load(Ordering::Acquire) == CANCELLED {
        return Ok(false);
    }
    if let Some(check) = check {
        tokio::select! {
            biased;
            _ = delivered.closed() => return Ok(false),
            _ = tokio::time::sleep_until(expires_at) => return Err(expired()),
            checked = check => checked?,
        }
    }
    if Instant::now() >= expires_at {
        return Err(expired());
    }
    Ok(state
        .compare_exchange(PENDING, WRITING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok())
}

/// Recheck held authority after queueing, immediately before the ordered writer
/// invokes its runtime handler. Implementations must not renew expired evidence
/// or perform runtime effects. A refusal leaves this conversation usable.
#[async_trait::async_trait]
pub trait ConversationInputGuard: Send + Sync {
    /// Cover the check future, every overlapping allocation and its returned
    /// error (including immutable sharing). The writer reserves before check().
    fn admitted_plan(
        &self,
    ) -> Result<crate::ingress_budget::AllocationPlan, crate::ingress_budget::AdmittedError> {
        Err(crate::ingress_budget::AdmittedError::Unsupported(
            "input authority guard has no admitted allocation plan",
        ))
    }

    async fn check(&self) -> crate::Result<()>;
}

/// Read-only live capability evidence. Retained runtime images can refuse a new
/// settings operation without interrupting their current conversation.
#[async_trait::async_trait]
pub trait ConversationSettingsSupport: Send + Sync {
    /// Read-only readiness of a recovered input path. Wait before queueing so
    /// cancellation and timeout cannot leave a delayed write behind.
    fn input_readiness(&self) -> Option<&dyn ConversationInputGuard> {
        None
    }

    /// Whether this attachment still has to confirm the recorded permission.
    /// It belongs to one attachment: a replacement answers for itself.
    // formal: no decision — No permission is open where nothing defers one.
    async fn attach_permission_open(&self) -> bool {
        false
    }

    /// Keep admitted watch storage through the complete delivery wait.
    async fn delivery_observation(&self) -> DeliveryObservation {
        DeliveryObservation::legacy(
            self.managed_context_progress().await,
            self.retained_history_deadline().await,
        )
    }
    async fn system_prompt_supported(&self) -> bool;
    /// A local, negative-only maintenance hint. Implementations must not perform
    /// runtime IO here. True still requires fresh admission and an exact receipt;
    /// unknown implementations retain the ordinary admission path.
    async fn managed_context_may_be_ready(&self) -> bool {
        true
    }
    /// Cursor advances only after the exact conversation output was durably
    /// recorded and acknowledged. Received bytes alone must never advance it.
    async fn managed_context_progress(&self) -> Option<watch::Receiver<u64>> {
        None
    }
    /// Active retained-history load's absolute deadline. A phase change may
    /// extend delivery only after the input has passed its authority guard.
    async fn retained_history_deadline(
        &self,
    ) -> Option<watch::Receiver<Option<tokio::time::Instant>>> {
        None
    }
    async fn managed_context_receipt(&self, _sequence: u64) -> Option<String> {
        None
    }
    async fn managed_transport_receipt(&self, sequence: u64) -> Option<String> {
        self.managed_context_receipt(sequence).await
    }
}

/// What is known about one attempt to hand input to the runtime link.
#[derive(Debug)]
pub enum ConversationSendOutcome {
    PreWriteFailure(AdapterError),
    WriteConfirmed,
    Ambiguous(AdapterError),
}

struct AbortOnDrop {
    handle: tokio::task::AbortHandle,
    state: Arc<AtomicU8>,
    armed: bool,
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if self.armed && !cancel_pending(&self.state) {
            self.handle.abort();
        }
    }
}

/// Sending half of a conversation channel.
#[derive(Clone)]
pub struct ConversationInputSender {
    inner: mpsc::Sender<PendingInput>,
    abort: tokio::task::AbortHandle,
    settings_support: Option<Arc<dyn ConversationSettingsSupport>>,
    restored_choices: crate::RetainedChoiceRestore,
}

impl std::fmt::Debug for ConversationInputSender {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConversationInputSender")
            .field("closed", &self.inner.is_closed())
            .field("capacity", &self.inner.capacity())
            .finish()
    }
}

impl ConversationInputSender {
    /// Spawn the single ordered writer for this conversation.
    // formal: core — Observe the original handler result and send its exact reply before continuing or closing. | Tokio writer and delivery acknowledgement | Preserve the same deadline, queue and guard order. | conversation_delivery_rules::delivery_route
    pub fn spawn<F, Fut>(capacity: usize, mut handler: F) -> Self
    where
        F: FnMut(ConversationInput) -> Fut + Send + 'static,
        Fut: Future<Output = crate::Result<()>> + Send + 'static,
    {
        use ConversationInput::{Configure, Prompt, RecoverablePrompt, RefreshContext, Steer};
        let (inner, mut pending) = mpsc::channel::<PendingInput>(capacity);
        let task = tokio::spawn(async move {
            while let Some(mut request) = pending.recv().await {
                match begin_write(
                    &mut request.delivered,
                    &request.state,
                    request.expires_at,
                    request.guard.as_ref().map(|guard| guard.check()),
                    || AdapterError::Unavailable(DELIVERY_EXPIRED.into()),
                )
                .await
                {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        let _ = request
                            .delivered
                            .send(ConversationSendOutcome::PreWriteFailure(error));
                        continue;
                    }
                }
                let input = request.input;
                let configuring =
                    matches!(input, Configure { .. } | RefreshContext { .. } | Steer(_));
                let refreshing = matches!(input, RefreshContext { .. });
                let prompt = matches!(input, Prompt(_) | RecoverablePrompt { .. });
                let result = handler(input).await;
                let status = match &result {
                    Ok(()) => HandlerResult::Written,
                    Err(AdapterError::Unsupported(_)) => HandlerResult::Unsupported,
                    Err(AdapterError::OperationIdentityConflict(_)) => HandlerResult::IdentityConflict,
                    Err(AdapterError::PromptNotWritten(_)) => HandlerResult::PromptNotWritten,
                    Err(_) => HandlerResult::Failure,
                };
                let route = delivery_route(configuring, refreshing, prompt, status);
                let outcome = match result {
                    Ok(()) => ConversationSendOutcome::WriteConfirmed,
                    Err(error) if matches!(route, DeliveryRoute::RefuseAndContinue | DeliveryRoute::RefuseAndClose) => {
                        ConversationSendOutcome::PreWriteFailure(error)
                    }
                    Err(error) => ConversationSendOutcome::Ambiguous(error),
                };
                let _ = request.delivered.send(outcome);
                if matches!(route, DeliveryRoute::RefuseAndClose | DeliveryRoute::AmbiguousAndClose) {
                    pending.close();
                    break;
                }
            }
        });
        Self {
            inner,
            abort: task.abort_handle(),
            settings_support: None,
            restored_choices: crate::RetainedChoiceRestore::NotAttempted,
        }
    }

    // formal: no decision — Carry the acknowledged session restore result.
    pub fn with_restored_choices(
        mut self,
        restored_choices: crate::RetainedChoiceRestore,
    ) -> Self {
        self.restored_choices = restored_choices;
        self
    }

    /// The model and effort outcome of this input's retained attachment.
    // formal: no decision — Read the attachment's restore result.
    pub fn restored_choices(&self) -> crate::RetainedChoiceRestore {
        self.restored_choices
    }

    pub fn with_settings_support(mut self, support: Arc<dyn ConversationSettingsSupport>) -> Self {
        self.settings_support = Some(support);
        self
    }

    pub async fn system_prompt_supported(&self) -> bool {
        match &self.settings_support {
            Some(support) => support.system_prompt_supported().await,
            None => false,
        }
    }

    pub async fn managed_context_receipt(&self, sequence: u64) -> Option<String> {
        self.settings_support
            .as_ref()?
            .managed_context_receipt(sequence)
            .await
    }

    pub async fn managed_transport_receipt(&self, sequence: u64) -> Option<String> {
        self.settings_support
            .as_ref()?
            .managed_transport_receipt(sequence)
            .await
    }

    /// Defer impossible maintenance without reading or mutating the runtime.
    /// This observation never authorizes a refresh and is not cached by callers.
    pub async fn managed_context_may_be_ready(&self) -> bool {
        match &self.settings_support {
            Some(support) => support.managed_context_may_be_ready().await,
            None => false,
        }
    }

    /// Whether the ordered input writer has stopped accepting work.
    pub fn is_closed(&self) -> bool {
        self.inner.is_closed()
    }

    /// Clones address one ordered writer. A replacement connection has its own.
    pub fn same_channel(&self, other: &Self) -> bool {
        self.inner.same_channel(&other.inner)
    }

    /// Wait for the local writer to confirm the operation was written.
    pub async fn send(&self, input: ConversationInput) -> crate::Result<()> {
        match self.send_classified(input).await {
            ConversationSendOutcome::WriteConfirmed => Ok(()),
            ConversationSendOutcome::PreWriteFailure(error)
            | ConversationSendOutcome::Ambiguous(error) => Err(error),
        }
    }

    /// Distinguish refusal before handler invocation from uncertain delivery.
    pub async fn send_classified(&self, input: ConversationInput) -> ConversationSendOutcome {
        let deadline = delivery_deadline(&input);
        self.send_with_deadline(input, None, deadline).await
    }

    pub async fn send_guarded(
        &self,
        input: ConversationInput,
        guard: Arc<dyn ConversationInputGuard>,
    ) -> ConversationSendOutcome {
        let deadline = delivery_deadline(&input);
        self.send_with_deadline(input, Some(guard), deadline).await
    }

    /// Confirm the permission that this attachment left open, through the same
    /// ordered writer and with its own time limit. Ask before a prompt is
    /// recorded: a prompt that may not begin has not been written. The guard
    /// is checked right before the write, after every earlier input.
    // formal: core — Confirm before recording. | prompt_permission::settled_prompt_attempt
    pub async fn confirm_permission(
        &self,
        guard: Arc<dyn ConversationInputGuard>,
    ) -> PromptAttempt {
        self.settle_permission(Some(guard)).await.0
    }

    /// One time limit covers the report of the attachment and the write. The
    /// guard's own refusal is reported.
    // formal: core — Supply the attachment's report and the delivery result. | Tokio timeout and ordered writer | Pass the exact report through permission_step and use the same original guard for confirmation. | prompt_permission::settled_prompt_attempt
    async fn settle_permission(
        &self,
        guard: Option<Arc<dyn ConversationInputGuard>>,
    ) -> (PromptAttempt, Option<AdapterError>) {
        let started = Instant::now();
        let deadline = delivery_deadline(&ConversationInput::ConfirmPermission);
        let open = match &self.settings_support {
            Some(support) => {
                tokio::time::timeout_at(started + deadline, support.attach_permission_open())
                    .await
                    .ok()
            }
            None => None,
        };
        let step = permission_step(self.settings_support.is_some(), open);
        let (write, refusal) = if step == PermissionStep::Confirm {
            match self
                .deliver(
                    ConversationInput::ConfirmPermission,
                    guard,
                    started,
                    deadline,
                )
                .await
            {
                ConversationSendOutcome::WriteConfirmed => (PermissionWrite::Acknowledged, None),
                ConversationSendOutcome::PreWriteFailure(error) => {
                    (PermissionWrite::Refused, Some(error))
                }
                ConversationSendOutcome::Ambiguous(_) => (PermissionWrite::Unanswered, None),
            }
        } else {
            (PermissionWrite::NotTried, None)
        };
        (settled_prompt_attempt(step, write), refusal)
    }

    // formal: core — Begin a prompt only after its permission, with the full time for the frame. | prompt_permission::settled_prompt_attempt
    async fn send_with_deadline(
        &self,
        input: ConversationInput,
        guard: Option<Arc<dyn ConversationInputGuard>>,
        deadline: Duration,
    ) -> ConversationSendOutcome {
        let prompt = matches!(
            input,
            ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
        );
        if prompt {
            let (attempt, refusal) = self.settle_permission(guard.clone()).await;
            if attempt == PromptAttempt::NotWritten {
                return ConversationSendOutcome::PreWriteFailure(refusal.unwrap_or_else(|| {
                    AdapterError::PromptNotWritten(PERMISSION_UNCONFIRMED.into())
                }));
            }
        }
        self.deliver(input, guard, Instant::now(), deadline).await
    }

    /// `started` is when the time limit began, which may be before this call.
    async fn deliver(
        &self,
        input: ConversationInput,
        guard: Option<Arc<dyn ConversationInputGuard>>,
        started: Instant,
        deadline: Duration,
    ) -> ConversationSendOutcome {
        use ConversationSendOutcome::PreWriteFailure;
        let expires_at = started + deadline;
        let refreshing = matches!(input, ConversationInput::RefreshContext { .. });
        let mut observation = DeliveryObservation::default();
        if let Some(support) = self
            .settings_support
            .as_ref()
            .filter(|_| !matches!(input, ConversationInput::Cancel))
        {
            if let Some(ready) = support.input_readiness() {
                // timeout_at polls readiness first, even on a late wakeup.
                match tokio::time::timeout_at(expires_at, ready.check()).await {
                    Ok(Ok(())) if Instant::now() < expires_at => {}
                    Ok(Err(error)) => return PreWriteFailure(error),
                    Ok(Ok(())) | Err(_) => {
                        return PreWriteFailure(AdapterError::InputAuthorityUnavailable(
                            "conversation authorization is pending".into(),
                        ))
                    }
                }
            }
            // The observer can wait behind runtime IO. Bound it before enqueue.
            if matches!(input, ConversationInput::Configure { .. }) || refreshing {
                match tokio::time::timeout_at(expires_at, support.delivery_observation()).await {
                    Ok(value) if Instant::now() < expires_at => observation = value,
                    Ok(_) | Err(_) => {
                        return PreWriteFailure(AdapterError::Unavailable(
                            "conversation delivery observation timed out".into(),
                        ))
                    }
                }
            }
        }
        let DeliveryObservation { progress, history } = observation;
        let (delivered, receipt) = oneshot::channel();
        let state = Arc::new(AtomicU8::new(PENDING));
        if let Err(error) = self.inner.try_send(PendingInput {
            input,
            guard,
            expires_at,
            state: state.clone(),
            delivered,
        }) {
            let error = match error {
                mpsc::error::TrySendError::Full(_) => AdapterError::Unavailable(
                    "the conversation input queue is not being consumed".into(),
                ),
                mpsc::error::TrySendError::Closed(_) => {
                    AdapterError::Unavailable("the conversation input task has ended".into())
                }
            };
            return PreWriteFailure(error);
        }

        // Once handler invocation starts, cancellation is ambiguous and retires
        // the generation. A still-pending request can be cancelled independently.
        let mut abort = AbortOnDrop {
            handle: self.abort.clone(),
            state: state.clone(),
            armed: true,
        };
        let outcome = receive_delivery(
            receipt, progress, history, &state, deadline, refreshing, started,
        )
        .await
        .unwrap_or_else(|detail| incomplete_delivery(&state, detail));
        if matches!(outcome, ConversationSendOutcome::Ambiguous(_)) {
            self.abort.abort();
        }
        abort.armed = false;
        outcome
    }
}

async fn receive_delivery<T, R>(
    mut receipt: R,
    mut progress: Option<DeliveryWatchReceiver<u64>>,
    mut history: Option<DeliveryWatchReceiver<Option<tokio::time::Instant>>>,
    state: &AtomicU8,
    deadline: Duration,
    refreshing: bool,
    started: tokio::time::Instant,
) -> Result<T, &'static str>
where
    R: Future<Output = Result<T, oneshot::error::RecvError>> + Unpin,
{
    let mut cursor = progress.as_ref().map_or(0, DeliveryWatchReceiver::latest);
    let limit = if refreshing && progress.is_some() {
        CONTEXT_DELIVERY_LIMIT
    } else {
        deadline
    };
    let mut loading = false;
    let idle = tokio::time::sleep_until(started + deadline);
    let absolute = tokio::time::sleep_until(started + limit);
    tokio::pin!(idle, absolute);
    loop {
        tokio::select! {
            biased;
            result = &mut receipt => {
                return result.map_err(|_| "the conversation input task ended before delivery");
            }
            changed = async {
                match history.as_mut() {
                    Some(value) => value.changed().await,
                    None => std::future::pending().await,
                }
            } => {
                if changed.is_err() {
                    history = None;
                    continue;
                }
                if state.load(Ordering::Acquire) == WRITING {
                    let until = history.as_mut()
                        .expect("watched history load").take_latest();
                    loading = until.is_some();
                    let now = tokio::time::Instant::now();
                    idle.as_mut().reset(now + idle_window(loading, deadline));
                    absolute.as_mut().reset(until.unwrap_or(now + limit));
                }
            }
            _ = &mut absolute => {
                return Err("the conversation input task exceeded its delivery limit");
            }
            _ = &mut idle => {
                return Err(DELIVERY_EXPIRED);
            }
            changed = async {
                match progress.as_mut() {
                    Some(value) => value.changed().await,
                    None => std::future::pending().await,
                }
            } => {
                if changed.is_err() {
                    progress = None;
                    continue;
                }
                let next = progress.as_ref().expect("watched progress").latest();
                if next > cursor {
                    cursor = next;
                    // Output from another queued operation must not extend a
                    // request that has not passed its authority guard yet.
                    if state.load(Ordering::Acquire) == WRITING && (loading || refreshing) {
                        idle.as_mut().reset(
                            tokio::time::Instant::now() + idle_window(loading, deadline),
                        );
                    }
                }
            }
        }
    }
}

fn idle_window(loading: bool, deadline: Duration) -> Duration {
    if loading {
        RETAINED_HISTORY_IDLE_DEADLINE
    } else {
        deadline
    }
}

fn cancel_pending(state: &AtomicU8) -> bool {
    state
        .compare_exchange(PENDING, CANCELLED, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
        || state.load(Ordering::Acquire) == CANCELLED
}

fn incomplete_delivery(state: &AtomicU8, detail: &str) -> ConversationSendOutcome {
    let error = AdapterError::Unavailable(detail.into());
    if cancel_pending(state) {
        ConversationSendOutcome::PreWriteFailure(error)
    } else {
        ConversationSendOutcome::Ambiguous(error)
    }
}

#[cfg(feature = "test-support")]
impl ConversationInputSender {
    /// Carry a simulated provider acknowledgement in an integration fixture.
    #[doc(hidden)]
    // formal: no decision — Reuse the input's existing restore observation field.
    pub fn with_fixture_restored_choices(self, restored: crate::RetainedChoiceRestore) -> Self {
        self.with_restored_choices(restored)
    }
}

/// Bidirectional attachment to one ACP conversation.
#[derive(Debug)]
pub struct ConversationChannel {
    pub input: ConversationInputSender,
    pub conversation_id: Option<String>,
}

#[cfg(test)]
#[path = "conversation_guard_tests.rs"]
mod guard_tests;

#[cfg(test)]
#[path = "conversation_progress_tests.rs"]
mod progress_tests;

#[cfg(test)]
#[path = "conversation_observation_tests.rs"]
mod observation_tests;
