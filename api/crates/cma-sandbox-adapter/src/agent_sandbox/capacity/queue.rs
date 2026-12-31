use super::admission::{
    bounded_capacity_wait, capacity_deadline_elapsed, capacity_ticket_remains,
    next_capacity_ticket, open_capacity_ready, queue_has_room, queued_capacity_attempt,
    remaining_capacity_waiters,
};
use super::*;
use std::time::Duration;
use tokio::time::Instant;

// RAII removes cancelled waiters synchronously; no detached cleanup task and no
// abandoned ticket can strand later work. Only ordinary requests queue.
struct Ticket {
    authority: Arc<RuntimeCapacityAuthority>,
    id: u64,
    started: Instant,
    outcome: &'static str,
}
impl Drop for Ticket {
    // formal: core — Remove only the cancelled ticket and wake remaining waiters. | agent_sandbox::capacity::admission::capacity_ticket_remains
    fn drop(&mut self) {
        let mut state = self
            .authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .queue
            .retain(|id| capacity_ticket_remains(*id, self.id));
        self.authority.record_queue(state.queue.len());
        metrics::histogram!("cma_adapter_runtime_queue_wait_seconds", "kind" => "request", "outcome" => self.outcome).record(self.started.elapsed().as_secs_f64());
        self.authority.wake.notify_waiters();
    }
}

struct PrivilegedWaiter {
    authority: Arc<RuntimeCapacityAuthority>,
}
impl Drop for PrivilegedWaiter {
    // formal: core — Decrement the registered priority count before notifying waiters. | agent_sandbox::capacity::admission::remaining_capacity_waiters
    fn drop(&mut self) {
        let mut state = self
            .authority
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.privileged_waiters = remaining_capacity_waiters(state.privileged_waiters);
        self.authority.wake.notify_waiters();
    }
}

impl RuntimeCapacityAuthority {
    // formal: core — Admit ordinary requests under the configured queue bound and only from the head ticket. | agent_sandbox::capacity::admission::queued_capacity_attempt
    pub async fn acquire_request(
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
            if immediate_capacity_attempt(
                RuntimePermitKind::Request,
                class,
                state.queue.len(),
                state.privileged_waiters,
            ) {
                if let Some(permit) = self.take(RuntimePermitKind::Request, class) {
                    return Ok(permit);
                }
            }
            if !queue_has_room(state.queue.len(), self.config.request_queue_limit) {
                return Err(self.refuse(
                    RuntimePermitKind::Request,
                    class,
                    RuntimeCapacityReason::QueueFull,
                ));
            }
            state.next_ticket = next_capacity_ticket(state.next_ticket);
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
            if capacity_deadline_elapsed(Instant::now().cmp(&deadline)) {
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
                if queued_capacity_attempt(
                    state.queue.front().copied(),
                    ticket.id,
                    state.privileged_waiters,
                ) {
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

    // formal: core — Register and wait for priority admission inside the capped timeout. | agent_sandbox::capacity::admission::bounded_capacity_wait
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
        let deadline = Instant::now()
            + Duration::from_nanos(bounded_capacity_wait(
                self.config.request_queue_max_wait.as_nanos(),
            ));
        loop {
            if capacity_deadline_elapsed(Instant::now().cmp(&deadline)) {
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
    // formal: core — Use the ordinary queue and priority observation before trying an unpooled request. | agent_sandbox::capacity::admission::immediate_capacity_attempt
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
                if immediate_capacity_attempt(
                    RuntimePermitKind::Request,
                    class,
                    state.queue.len(),
                    state.privileged_waiters,
                ) {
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
    // formal: core — Respect the original queue and priority state for a nonblocking open attempt. | agent_sandbox::capacity::admission::immediate_capacity_attempt
    pub fn try_acquire_open_request(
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
        if immediate_capacity_attempt(
            RuntimePermitKind::Request,
            class,
            state.queue.len(),
            state.privileged_waiters,
        ) {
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
    // formal: core — Check the observed queue, reserve and priority waiters without taking a permit. | agent_sandbox::capacity::admission::open_capacity_ready
    pub async fn wait_open_request_available(
        self: &Arc<Self>,
        class: RuntimeWorkloadClass,
    ) -> Result<(), RuntimeCapacityFailure> {
        let class = class.effective();
        let deadline = (class != RuntimeWorkloadClass::Ordinary).then(|| {
            Instant::now()
                + Duration::from_nanos(bounded_capacity_wait(
                    self.config.request_queue_max_wait.as_nanos(),
                ))
        });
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
                if capacity_deadline_elapsed(Instant::now().cmp(&deadline)) {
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
                let ready = open_capacity_ready(
                    class,
                    available,
                    reserve,
                    state.queue.len(),
                    state.privileged_waiters,
                );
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
