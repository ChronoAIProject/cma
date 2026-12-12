use std::future::Future;
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};

use crate::ingress_budget::{observation::DeliveryWatchReceiver, DeliveryObservation};
use crate::{AdapterError, ConversationInput};

#[path = "conversation_admitted.rs"]
pub(crate) mod admitted;

const DELIVERY_DEADLINE: Duration = Duration::from_secs(2);
pub(crate) const RETAINED_HISTORY_IDLE_DEADLINE: Duration = Duration::from_secs(5 * 60);
const CONTEXT_DELIVERY_LIMIT: Duration = Duration::from_secs(120);

struct PendingInput {
    input: ConversationInput,
    guard: Option<Arc<dyn ConversationInputGuard>>,
    state: Arc<AtomicU8>,
    delivered: oneshot::Sender<ConversationSendOutcome>,
}

const PENDING: u8 = 0;
const WRITING: u8 = 1;
const CANCELLED: u8 = 2;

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
    pub fn spawn<F, Fut>(capacity: usize, mut handler: F) -> Self
    where
        F: FnMut(ConversationInput) -> Fut + Send + 'static,
        Fut: Future<Output = crate::Result<()>> + Send + 'static,
    {
        let (inner, mut pending) = mpsc::channel::<PendingInput>(capacity);
        let task = tokio::spawn(async move {
            while let Some(PendingInput {
                input,
                guard,
                state,
                mut delivered,
            }) = pending.recv().await
            {
                if delivered.is_closed() || state.load(Ordering::Acquire) == CANCELLED {
                    continue;
                }
                if let Some(guard) = guard {
                    let checked = tokio::select! {
                        biased;
                        _ = delivered.closed() => continue,
                        checked = guard.check() => checked,
                    };
                    if let Err(error) = checked {
                        let _ = delivered.send(ConversationSendOutcome::PreWriteFailure(error));
                        continue;
                    }
                }
                // Cancellation wins only while no handler can have run. This
                // CAS makes a timeout/refusal safe even after queue admission.
                if state
                    .compare_exchange(PENDING, WRITING, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    continue;
                }
                let configuring = matches!(
                    input,
                    ConversationInput::Configure { .. }
                        | ConversationInput::RefreshContext { .. }
                        | ConversationInput::Steer(_)
                );
                let refreshing = matches!(input, ConversationInput::RefreshContext { .. });
                let prompt = matches!(
                    input,
                    ConversationInput::Prompt(_) | ConversationInput::RecoverablePrompt { .. }
                );
                let result = handler(input).await;
                // These handlers reserve Unsupported for a definitive refusal
                // before any runtime mutation; later failures are ambiguous.
                let refused = configuring && matches!(result, Err(AdapterError::Unsupported(_)))
                    || refreshing
                        && matches!(result, Err(AdapterError::OperationIdentityConflict(_)));
                let failed = result.is_err() && !refused;
                let outcome = match result {
                    Err(error @ AdapterError::PromptNotWritten(_)) if prompt => {
                        ConversationSendOutcome::PreWriteFailure(error)
                    }
                    Err(error) if refused => ConversationSendOutcome::PreWriteFailure(error),
                    Ok(()) => ConversationSendOutcome::WriteConfirmed,
                    Err(error) => ConversationSendOutcome::Ambiguous(error),
                };
                let _ = delivered.send(outcome);
                if failed {
                    pending.close();
                    break;
                }
            }
        });
        Self {
            inner,
            abort: task.abort_handle(),
            settings_support: None,
        }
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
        let deadline = if matches!(
            input,
            ConversationInput::Configure { .. }
                | ConversationInput::RefreshContext { .. }
                | ConversationInput::Steer(_)
        ) {
            Duration::from_secs(15)
        } else {
            DELIVERY_DEADLINE
        };
        self.send_with_deadline(input, None, deadline).await
    }

    pub async fn send_guarded(
        &self,
        input: ConversationInput,
        guard: Arc<dyn ConversationInputGuard>,
    ) -> ConversationSendOutcome {
        let deadline = if matches!(
            input,
            ConversationInput::Configure { .. }
                | ConversationInput::RefreshContext { .. }
                | ConversationInput::Steer(_)
        ) {
            Duration::from_secs(15)
        } else {
            DELIVERY_DEADLINE
        };
        self.send_with_deadline(input, Some(guard), deadline).await
    }

    async fn send_with_deadline(
        &self,
        input: ConversationInput,
        guard: Option<Arc<dyn ConversationInputGuard>>,
        deadline: Duration,
    ) -> ConversationSendOutcome {
        let started = tokio::time::Instant::now();
        let refreshing = matches!(input, ConversationInput::RefreshContext { .. });
        if !matches!(input, ConversationInput::Cancel) {
            if let Some(ready) = self
                .settings_support
                .as_ref()
                .and_then(|s| s.input_readiness())
            {
                match tokio::time::timeout_at(started + deadline, ready.check()).await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => return ConversationSendOutcome::PreWriteFailure(error),
                    Err(_) => {
                        return ConversationSendOutcome::PreWriteFailure(
                            AdapterError::InputAuthorityUnavailable(
                                "conversation authorization is pending".into(),
                            ),
                        )
                    }
                }
            }
        }
        let observation = async {
            if matches!(input, ConversationInput::Configure { .. }) || refreshing {
                match &self.settings_support {
                    Some(support) => support.delivery_observation().await,
                    None => DeliveryObservation::default(),
                }
            } else {
                DeliveryObservation::default()
            }
        };
        // A reliable-output observer can wait behind an inbound runtime request
        // doing socket or credential IO. Bound that wait before queue admission.
        let DeliveryObservation { progress, history } =
            match tokio::time::timeout_at(started + deadline, observation).await {
                Ok(observation) => observation,
                Err(_) => {
                    return ConversationSendOutcome::PreWriteFailure(AdapterError::Unavailable(
                        "conversation delivery observation timed out".into(),
                    ));
                }
            };
        let (delivered, receipt) = oneshot::channel();
        let state = Arc::new(AtomicU8::new(PENDING));
        if let Err(error) = self.inner.try_send(PendingInput {
            input,
            guard,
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
            return ConversationSendOutcome::PreWriteFailure(error);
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
                return Err("the conversation input task did not deliver the operation");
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
