//! Relay request classes retain independent permits through response completion.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_capacity_spec.rs");
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Observer,
    Ordinary,
    Control,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyBudget {
    Classification,
    Control,
    Common,
}

// Rule — The local stop action is POST with a nonempty opaque ID and the single final operation stop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_stop_route_rule(method, id, action, result)))]
pub fn local_stop_route(method: &str, id: &str, action: &str) -> bool {
    method == "POST" && !id.is_empty() && action == "stop"
}

// Rule — Only the public POST run endpoint uses the classification budget before the command kind is known.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mixed_submission_rule(method, path, result)))]
pub fn mixed_submission(method: &str, path: &str) -> bool {
    method == "POST" && path == "/api/v1/agui/run"
}

// Rule — Live routes take the observer pool even when the final segment looks like a control. Other controls use the independent mutation pool.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_class_rule(prefix, method, tail, cancelled, stop, result)))]
pub fn relay_class(
    prefix: &str,
    method: &str,
    tail: &str,
    cancelled: Option<&str>,
    stop: bool,
) -> Class {
    if prefix == "/internal/agent-manager/v1/live/" {
        Class::Observer
    } else if prefix == "/internal/agent-manager/v1/control/"
        || cancelled.is_some()
        || stop
        || (method == "POST" && (tail == "recover-worktree" || tail == "skills"))
    {
        Class::Control
    } else {
        Class::Ordinary
    }
}

// Rule — Mixed runs are charged for classification before controls get their dedicated budget. Every other route uses the common budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_budget_rule(mixed, class, result)))]
pub fn body_budget(mixed: bool, class: Class) -> BodyBudget {
    if mixed {
        BodyBudget::Classification
    } else if matches!(class, Class::Control) {
        BodyBudget::Control
    } else {
        BodyBudget::Common
    }
}

// Rule — A reduced live cap keeps all outstanding permits, admitting only unused space below the selected ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_room_rule(maximum, free, fallback, current, result)))]
pub fn ordinary_room(maximum: usize, free: usize, fallback: u16, current: Option<u16>) -> usize {
    let limit = match current {
        Some(limit) => limit,
        None => fallback,
    } as usize;
    let held = maximum.saturating_sub(free);
    limit.saturating_sub(held)
}

// Rule — Only a public control that failed immediate acquisition enters the bounded waiter queue.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_permit_rule(class, acquired, result)))]
pub fn queued_permit(class: Class, acquired: bool) -> bool {
    !acquired && matches!(class, Class::Control)
}

// Rule — Only ordinary requests acquire the admission mutex before consulting the live limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures serialize_ordinary_rule(class, result)))]
pub fn serialize_ordinary(class: Class) -> bool {
    matches!(class, Class::Ordinary)
}

// Rule — Borrow the semaphore belonging to exactly the requested relay class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures class_pool_rule(class, ordinary, control, observer, result)))]
pub fn class_pool<'a, T>(class: Class, ordinary: &'a T, control: &'a T, observer: &'a T) -> &'a T {
    match class {
        Class::Ordinary => ordinary,
        Class::Control => control,
        Class::Observer => observer,
    }
}

// Rule — Physical pools govern the other classes. An ordinary request also needs at least one live slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admit_ordinary_rule(class, remaining, result)))]
pub fn admit_ordinary(class: Class, remaining: usize) -> bool {
    !matches!(class, Class::Ordinary) || remaining != 0
}

// Rule — The acquisition and release counters use the same exact label for each class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_label_rule(class, result)))]
pub fn slot_label(class: Class) -> &'static str {
    match class {
        Class::Observer => "observer",
        Class::Ordinary => "ordinary",
        Class::Control => "control",
    }
}

// Rule — Only an observer receives the observer-specific capacity problem. Retain the caller-supplied problem verbatim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_refusal_rule(observer, stream, standard, result)))]
pub fn capacity_refusal<T>(observer: bool, stream: T, standard: T) -> T {
    if observer {
        stream
    } else {
        standard
    }
}

use crate::queued_cancellation;
use axum::http::Method;
use layer2_core::platform::{ConcurrencySettings, MAX_ORDINARY_RELAY_REQUESTS};
use std::sync::{Arc, Mutex};
use tokio::sync::{watch, OwnedSemaphorePermit, Semaphore};

/// Three runtime values from the application configuration.
#[derive(Clone, Copy)]
pub struct RelayCapacityConfig {
    pub ordinary_limit: u16,
    pub control_limit: usize,
    pub observer_limit: usize,
}

#[cfg(test)]
impl Default for RelayCapacityConfig {
    fn default() -> Self {
        Self {
            ordinary_limit: layer2_core::platform::DEFAULT_ORDINARY_RELAY_REQUESTS,
            control_limit: 84,
            observer_limit: 384,
        }
    }
}

// formal: core — Supply literal method and path tokens; queued cancellation validates its own raw route. | relay_capacity::relay_class
pub fn class(path: &str, method: &Method) -> Class {
    let prefix = path
        .match_indices('/')
        .nth(4)
        .and_then(|(end, _)| path.get(..=end));
    let tail = path.rsplit_once('/').map_or("", |(_, last)| last);
    relay_class(
        prefix.unwrap_or_default(),
        method.as_str(),
        tail,
        queued_cancellation::path_agent(path, method),
        local_stop(path, method),
    )
}

// formal: core — Pass the unmodified operation fragment after the identifier, preserving a trailing slash. | relay_capacity::local_stop_route
pub fn local_stop(path: &str, method: &Method) -> bool {
    let Some((id, action)) = path.strip_prefix("/api/v1/agents/")
        .and_then(|path| path.split_once('/')) else {
        return false;
    };
    local_stop_route(method.as_str(), id, action)
}

// formal: core — Borrow the selected request budget without acquiring a permit. | relay_capacity::body_budget
pub fn body_intake<'a>(
    path: &str,
    method: &Method,
    classification: &'a Arc<Semaphore>,
    control: &'a Arc<Semaphore>,
    common: &'a Arc<Semaphore>,
) -> &'a Arc<Semaphore> {
    match body_budget(mixed_submission(method.as_str(), path), class(path, method)) {
        BodyBudget::Classification => classification,
        BodyBudget::Control => control,
        BodyBudget::Common => common,
    }
}

// formal: core — The requested wire endpoint determines the run classification. | relay_capacity::mixed_submission
pub fn mixed_run(path: &str, method: &Method) -> bool {
    mixed_submission(method.as_str(), path)
}
impl Class {
    // formal: core — Use the class name already used for acquisition and release. | relay_capacity::slot_label
    pub fn label(self) -> &'static str {
        slot_label(self)
    }
}
pub struct Pools {
    control: Arc<Semaphore>,
    control_waiters: Semaphore,
    observer: Arc<Semaphore>,
    ordinary: Arc<Semaphore>,
    ordinary_default: u16,
    concurrency: Option<watch::Receiver<(u64, ConcurrencySettings)>>,
    ordinary_admission: Mutex<()>,
}

impl Pools {
    // formal: no decision — Allocate independent semaphores, a watch subscription and the serialized ordinary ledger.
    pub fn new(
        capacity: RelayCapacityConfig,
        concurrency: Option<watch::Receiver<(u64, ConcurrencySettings)>>,
    ) -> Self {
        Self {
            control: Arc::new(Semaphore::new(capacity.control_limit)),
            control_waiters: Semaphore::new(capacity.control_limit),
            observer: Arc::new(Semaphore::new(capacity.observer_limit)),
            ordinary: Arc::new(Semaphore::new(usize::from(MAX_ORDINARY_RELAY_REQUESTS))),
            ordinary_default: capacity.ordinary_limit,
            concurrency,
            ordinary_admission: Mutex::new(()),
        }
    }

    // formal: core — Apply the ordinary ceiling only to the ordinary class of the selected pool. | relay_capacity::serialize_ordinary
    pub fn available(&self, class: Class) -> usize {
        let pool = self.for_class(class);
        if serialize_ordinary(class) {
            self.ordinary_available(pool)
        } else {
            pool.available_permits()
        }
    }

    // formal: core — Read the live ceiling once and apply it to the original pool's available permits. | relay_capacity::ordinary_room
    fn ordinary_available(&self, pool: &Arc<Semaphore>) -> usize {
        let updated = match &self.concurrency {
            Some(current) => current.borrow().1.ordinary_relay_requests,
            None => None,
        };
        let limit = usize::from(MAX_ORDINARY_RELAY_REQUESTS);
        let free = pool.available_permits();
        ordinary_room(limit, free, self.ordinary_default, updated)
    }

    // formal: core — Hold the ordinary admission mutex across both the live check and the immediate semaphore attempt. | relay_capacity::admit_ordinary
    fn try_acquire(&self, class: Class) -> Option<OwnedSemaphorePermit> {
        // Serialize the check and acquisition on this shared ledger. Existing
        // responses keep their original permit across a limit reduction.
        let _admission = serialize_ordinary(class).then(|| self.ordinary_admission.lock().unwrap());
        if !admit_ordinary(
            class,
            if serialize_ordinary(class) {
                self.available(class)
            } else {
                0
            },
        ) {
            return None;
        }
        self.for_class(class).clone().try_acquire_owned().ok()
    }

    // Only authenticated public controls wait, before ownership resolution.
    // Peers and maintenance never queue behind work that may need them.
    // formal: core — Reserve one waiter for an exhausted authenticated control and race coordinator retirement against the bounded acquire. | relay_capacity::queued_permit
    async fn public(
        &self,
        class: Class,
        stopped: impl std::future::Future<Output = ()>,
    ) -> Option<OwnedSemaphorePermit> {
        let permit = self.try_acquire(class);
        if !queued_permit(class, permit.is_some()) {
            return permit;
        }
        let _waiter = self.control_waiters.try_acquire().ok()?;
        tokio::select! {
            biased;
            _ = stopped => None,
            permit = tokio::time::timeout(std::time::Duration::from_millis(500), self.for_class(class).clone().acquire_owned()) => permit.ok()?.ok(),
        }
    }

    // formal: core — Forward each original semaphore to the class selection. | relay_capacity::class_pool
    fn for_class(&self, class: Class) -> &Arc<Semaphore> {
        class_pool(class, &self.ordinary, &self.control, &self.observer)
    }
}

pub struct Permit {
    permit: Option<OwnedSemaphorePermit>,
    class: Class,
}
impl Drop for Permit {
    // formal: core — Release the permit before decrementing the corresponding metrics series. | relay_capacity::slot_label
    fn drop(&mut self) {
        drop(self.permit.take());
        metrics::gauge!("cma_relay_permits_in_use", "class" => slot_label(self.class))
            .decrement(1.);
    }
}

impl Pools {
    // formal: no decision — Expose the current waiter semaphore reading for the integration fixtures.
    pub fn available_control_waiters(&self) -> usize {
        self.control_waiters.available_permits()
    }

    // formal: core — Nonpublic requests try their independent ledger exactly once. | relay_capacity::admit_ordinary
    pub fn acquire(&self, class: Class) -> Result<Permit, ()> {
        Permit::record(class, self.try_acquire(class))
    }

    // formal: core — The coordinator supplies the drain future without authorizing a wait for any other class. | relay_capacity::queued_permit
    pub async fn acquire_public(
        &self,
        class: Class,
        stopped: impl std::future::Future<Output = ()>,
    ) -> Result<Permit, ()> {
        Permit::record(class, self.public(class, stopped).await)
    }
}

impl Permit {
    // formal: core — Record the acquisition or refusal returned by Tokio using the same class as release. | relay_capacity::slot_label
    fn record(class: Class, permit: Option<OwnedSemaphorePermit>) -> Result<Self, ()> {
        let Some(permit) = permit else {
            metrics::counter!("cma_relay_refusals_total", "class" => slot_label(class), "reason" => "slots_exhausted").increment(1);
            return Err(());
        };
        metrics::gauge!("cma_relay_permits_in_use", "class" => slot_label(class)).increment(1.);
        metrics::counter!("cma_relay_acquisitions_total", "class" => slot_label(class))
            .increment(1);
        Ok(Permit {
            permit: Some(permit),
            class,
        })
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use std::{future::pending, time::Duration};
    use tokio::sync::watch;

    #[tokio::test(start_paused = true)]
    async fn one_hundred_public_controls_share_bounded_capacity() {
        let capacity = RelayCapacityConfig::default();
        let pools = Pools::new(capacity, None);
        let started = tokio::time::Instant::now();
        let mut clients = Box::pin(futures_util::future::join_all((0..100).map(|id| {
            let pools = &pools;
            async move {
                let path = match id % 4 {
                    0 => format!("/api/v1/agents/agent_{id}/stop"),
                    1 => {
                        format!("/api/v2/agents/agent_{id}/responses/resp_{id}/queued-cancellation")
                    }
                    2 => format!("/api/v1/agents/agent_{id}/skills"),
                    _ => format!("/api/v1/agents/agent_{id}/recover-worktree"),
                };
                let class = class(&path, &axum::http::Method::POST);
                assert_eq!(class, Class::Control);
                let slot = pools.public(class, pending()).await.unwrap();
                tokio::time::sleep(Duration::from_millis(200)).await;
                drop(slot);
            }
        })));
        assert!(futures_util::poll!(&mut clients).is_pending());
        assert_eq!(pools.available(Class::Control), 0);
        assert_eq!(
            pools.available(Class::Ordinary),
            usize::from(capacity.ordinary_limit)
        );
        assert_eq!(pools.available(Class::Observer), capacity.observer_limit);
        clients.await;
        assert_eq!(started.elapsed(), Duration::from_millis(400));
        assert_eq!(pools.available(Class::Control), capacity.control_limit);
        assert_eq!(
            pools.control_waiters.available_permits(),
            capacity.control_limit
        );
    }

    #[tokio::test(start_paused = true)]
    async fn saturated_public_reads_and_peer_controls_do_not_join_the_control_queue() {
        let pools = Pools::new(
            RelayCapacityConfig {
                ordinary_limit: 1,
                observer_limit: 1,
                control_limit: 1,
            },
            None,
        );
        let _active = pools.try_acquire(Class::Control).unwrap();
        let started = tokio::time::Instant::now();
        for class in [Class::Ordinary, Class::Observer] {
            let _held = pools.try_acquire(class).unwrap();
            assert!(pools.public(class, pending()).await.is_none());
        }
        assert!(pools.try_acquire(Class::Control).is_none());
        assert_eq!(pools.control_waiters.available_permits(), 1);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn full_control_queue_cancellation_deadline_and_drain_leave_active_calls_intact() {
        let pools = Pools::new(
            RelayCapacityConfig {
                control_limit: 1,
                ..Default::default()
            },
            None,
        );
        let active = pools.public(Class::Control, pending()).await.unwrap();
        let mut waiting = Box::pin(pools.public(Class::Control, pending()));
        assert!(futures_util::poll!(&mut waiting).is_pending());
        let started = tokio::time::Instant::now();
        assert!(pools.try_acquire(Class::Control).is_none());
        assert!(pools.public(Class::Control, pending()).await.is_none());
        assert_eq!(started.elapsed(), Duration::ZERO);
        drop(waiting);
        assert_eq!(pools.control_waiters.available_permits(), 1);
        assert!(pools.public(Class::Control, pending()).await.is_none());
        assert_eq!(started.elapsed(), Duration::from_millis(500));
        let (drain, signal) = tokio::sync::oneshot::channel();
        let mut retiring = Box::pin(pools.public(Class::Control, async { signal.await.unwrap() }));
        assert!(futures_util::poll!(&mut retiring).is_pending());
        drain.send(()).unwrap();
        assert!(retiring.await.is_none());
        assert_eq!(started.elapsed(), Duration::from_millis(500));
        assert_eq!(pools.control_waiters.available_permits(), 1);
        assert_eq!(pools.available(Class::Control), 0);
        drop(active);
        assert_eq!(pools.available(Class::Control), 1);
    }

    #[test]
    fn ordinary_limit_changes_preserve_held_permits_and_independent_control_slots() {
        let (updates, limits) = watch::channel((0, ConcurrencySettings::default()));
        let pools = Pools::new(
            RelayCapacityConfig {
                ordinary_limit: 2,
                ..Default::default()
            },
            Some(limits),
        );
        let first = pools.try_acquire(Class::Ordinary).unwrap();
        let second = pools.try_acquire(Class::Ordinary).unwrap();
        assert!(pools.try_acquire(Class::Ordinary).is_none());
        updates.send_replace((
            1,
            ConcurrencySettings {
                ordinary_relay_requests: Some(3),
                ..Default::default()
            },
        ));
        let third = pools
            .try_acquire(Class::Ordinary)
            .expect("operator increase admits the third request");
        updates.send_replace((
            2,
            ConcurrencySettings {
                ordinary_relay_requests: Some(1),
                ..Default::default()
            },
        ));
        assert!(pools.try_acquire(Class::Ordinary).is_none());
        assert!(pools.try_acquire(Class::Control).is_some());
        assert!(pools.try_acquire(Class::Observer).is_some());
        drop((first, second));
        assert!(pools.try_acquire(Class::Ordinary).is_none());
        drop(third);
        let remaining = pools.try_acquire(Class::Ordinary).unwrap();
        assert!(pools.try_acquire(Class::Ordinary).is_none());
        updates.send_replace((3, ConcurrencySettings::default()));
        let inherited = pools.try_acquire(Class::Ordinary).unwrap();
        assert!(pools.try_acquire(Class::Ordinary).is_none());
        drop((remaining, inherited));
    }
}
