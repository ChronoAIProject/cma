use crate::agent_sandbox::RuntimeWorkloadScope;
use super::*;
use std::time::Duration;
use tokio::time::Instant;

// Bounded priority wait for Continuity/Control requests so transient cap spikes
// do not trigger immediate pre-send refusal while staying well inside the 3s
// ownership negotiation deadline.
const PRIVILEGED_WAIT_CAP: Duration = Duration::from_millis(250);

// RAII removes cancelled waiters synchronously; no detached cleanup task and no
// abandoned ticket can strand later work. Only ordinary requests queue.
struct Ticket {
    authority: Arc<RuntimeCapacityAuthority>,
    id: u64,
    started: Instant,
    outcome: &'static str,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        let mut state = self
            .authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.queue.retain(|id| *id != self.id);
        self.authority.record_queue(state.queue.len());
        metrics::histogram!("cma_adapter_runtime_queue_wait_seconds", "kind" => "request", "outcome" => self.outcome).record(self.started.elapsed().as_secs_f64());
        self.authority.wake.notify_waiters();
    }
}

struct PrivilegedWaiter {
    authority: Arc<RuntimeCapacityAuthority>,
}
impl Drop for PrivilegedWaiter {
    fn drop(&mut self) {
        let mut state = self
            .authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.privileged_waiters = state.privileged_waiters.saturating_sub(1);
        self.authority.wake.notify_waiters();
    }
}

impl RuntimeCapacityAuthority {
    pub(crate) async fn acquire_request(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Result<RuntimePermit, RuntimeCapacityFailure> {
        let class = class.effective();
        if class != RuntimeWorkloadClass::Ordinary {
            return self.acquire_privileged_request(class).await;
        }
        if self.config.request_queue_limit == 0 {
            return self.try_acquire(RuntimePermitKind::Request, class);
        }
        let mut ticket = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if state.queue.is_empty() && state.privileged_waiters == 0 {
                if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                    return Ok(permit);
                }
            }
            if state.queue.len() >= self.config.request_queue_limit {
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::QueueFull,
                ));
            }
            state.next_ticket = state.next_ticket.wrapping_add(1);
            let id = state.next_ticket;
            state.queue.push_back(id);
            metrics::counter!("cma_adapter_runtime_queued_total", "kind" => "request").increment(1);
            self.record_queue(state.queue.len());
            Ticket {
                authority: self.clone(),
                id,
                started: Instant::now(),
                outcome: "cancelled",
            }
        };
        let deadline = ticket.started + self.config.request_queue_max_wait;
        loop {
            if Instant::now() >= deadline {
                ticket.outcome = "timed_out";
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::QueueTimedOut,
                ));
            }
            // Register before checking availability so release cannot be missed.
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.privileged_waiters == 0 && state.queue.front() == Some(&ticket.id) {
                    if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                        state.queue.pop_front();
                        ticket.outcome = "acquired";
                        return Ok(permit);
                    }
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                ticket.outcome = "timed_out";
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::QueueTimedOut,
                ));
            }
        }
    }

    async fn acquire_privileged_request(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Result<RuntimePermit, RuntimeCapacityFailure> {
        {
            let _state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                return Ok(permit);
            }
        }
        let _waiter = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                return Ok(permit);
            }
            state.privileged_waiters += 1;
            PrivilegedWaiter {
                authority: self.clone(),
            }
        };
        let deadline = Instant::now() + self.config.request_queue_max_wait.min(PRIVILEGED_WAIT_CAP);
        loop {
            if Instant::now() >= deadline {
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::Exhausted,
                ));
            }
            // Register before checking availability so release cannot be missed.
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let _state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                    return Ok(permit);
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::Exhausted,
                ));
            }
        }
    }

    /// Admit an unpooled `open_agent_complete` request within the existing
    /// request cap while keeping Continuity/Control headroom protected.
    /// Waiters hold zero `RuntimePermit`s until capacity opens.
    #[cfg(test)]
    pub(crate) async fn acquire_open_request(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Result<RuntimePermit, RuntimeCapacityFailure> {
        let class = class.effective();
        if class != RuntimeWorkloadClass::Ordinary {
            return self.acquire_privileged_request(class).await;
        }
        let reserve = self.unpooled_request_reserve();
        loop {
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if state.privileged_waiters == 0 && state.queue.is_empty() {
                    if let Some(permit) =
                        self.take_with_reserve(RuntimePermitKind::Request, class, reserve)
                    {
                        return Ok(permit);
                    }
                }
            }
            notified.await;
        }
    }

    /// Non-blocking attempt to acquire an unpooled open-request permit so
    /// callers holding a unified session slot never block across permit wait.
    pub(crate) fn try_acquire_open_request(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Option<RuntimePermit> {
        let class = class.effective();
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if class != RuntimeWorkloadClass::Ordinary {
            return self.take(RuntimePermitKind::Request, class);
        }
        if state.privileged_waiters == 0 && state.queue.is_empty() {
            return self.take_with_reserve(
                RuntimePermitKind::Request,
                class,
                self.unpooled_request_reserve(),
            );
        }
        None
    }

    /// Wait until an unpooled open-request permit can be retried without
    /// holding either a session slot or a request permit during the wait.
    pub(crate) async fn wait_open_request_available(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Result<(), RuntimeCapacityFailure> {
        let class = class.effective();
        let deadline = (class != RuntimeWorkloadClass::Ordinary)
            .then(|| Instant::now() + self.config.request_queue_max_wait.min(PRIVILEGED_WAIT_CAP));
        let _waiter = if class != RuntimeWorkloadClass::Ordinary {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.requests.available_permits() > 0 {
                return Ok(());
            }
            state.privileged_waiters += 1;
            Some(PrivilegedWaiter {
                authority: self.clone(),
            })
        } else {
            None
        };
        let reserve = self.unpooled_request_reserve();
        loop {
            if let Some(deadline) = deadline {
                if Instant::now() >= deadline {
                    return Err(self.refuse(
                        RuntimePermitKind::Request,
                        class,
                        RuntimeCapacityReason::Exhausted,
                    ));
                }
            }
            let notified = self.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let available = self.requests.available_permits();
                let ready = if class != RuntimeWorkloadClass::Ordinary {
                    available > 0
                } else {
                    state.privileged_waiters == 0 && state.queue.is_empty() && available > reserve
                };
                if ready {
                    return Ok(());
                }
            }
            if let Some(deadline) = deadline {
                if tokio::time::timeout_at(deadline, notified).await.is_err() {
                    return Err(self.refuse(
                        RuntimePermitKind::Request,
                        class,
                        RuntimeCapacityReason::Exhausted,
                    ));
                }
            } else {
                notified.await;
            }
        }
    }
}
