//! Relay request classes retain independent permits through response completion.
use super::*;
use crate::config::RelayCapacityConfig;
use layer2_core::platform::{ConcurrencySettings, MAX_ORDINARY_RELAY_REQUESTS};
use std::sync::Mutex;
use tokio::sync::{watch, OwnedSemaphorePermit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Class {
    Observer,
    Ordinary,
    Control,
}

pub(super) fn class(path: &str, method: &axum::http::Method) -> Class {
    if path.starts_with("/internal/agent-manager/v1/live/") {
        Class::Observer
    } else if path.starts_with("/internal/agent-manager/v1/control/")
        || queued_cancellation::path_agent(path, method).is_some()
        || local_stop(path, method)
        || (*method == axum::http::Method::POST
            && (path.ends_with("/recover-worktree") || path.ends_with("/skills")))
    {
        Class::Control
    } else {
        Class::Ordinary
    }
}
pub(super) fn mixed_run(path: &str, method: &axum::http::Method) -> bool {
    *method == axum::http::Method::POST && path == "/api/v1/agui/run"
}

impl Relay {
    pub(super) fn body_intake(&self, path: &str, method: &axum::http::Method) -> &Arc<Semaphore> {
        if mixed_run(path, method) {
            &self.run_classification_budget
        } else if class(path, method) == Class::Control {
            &self.control_body_budget
        } else {
            &self.body_budget
        }
    }
}

pub(super) fn local_stop(path: &str, method: &axum::http::Method) -> bool {
    *method == axum::http::Method::POST
        && path
            .strip_prefix("/api/v1/agents/")
            .and_then(|path| path.split_once('/'))
            .is_some_and(|(id, suffix)| !id.is_empty() && suffix == "stop")
}

impl Class {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Observer => "observer",
            Self::Ordinary => "ordinary",
            Self::Control => "control",
        }
    }
}
pub(super) struct Pools {
    control: Arc<Semaphore>,
    control_waiters: Semaphore,
    observer: Arc<Semaphore>,
    ordinary: Arc<Semaphore>,
    ordinary_default: u16,
    concurrency: Option<watch::Receiver<(u64, ConcurrencySettings)>>,
    ordinary_admission: Mutex<()>,
}

impl Pools {
    pub(super) fn new(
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

    fn available(&self, class: Class) -> usize {
        if class != Class::Ordinary {
            return self.for_class(class).available_permits();
        }
        let limit = self
            .concurrency
            .as_ref()
            .and_then(|current| current.borrow().1.ordinary_relay_requests)
            .unwrap_or(self.ordinary_default);
        let held = usize::from(MAX_ORDINARY_RELAY_REQUESTS) - self.ordinary.available_permits();
        usize::from(limit).saturating_sub(held)
    }

    fn try_acquire(&self, class: Class) -> Option<OwnedSemaphorePermit> {
        // Serialize the check and acquisition on this shared ledger. Existing
        // responses keep their original permit across a limit reduction.
        let _admission =
            (class == Class::Ordinary).then(|| self.ordinary_admission.lock().unwrap());
        if class == Class::Ordinary && self.available(class) == 0 {
            return None;
        }
        self.for_class(class).clone().try_acquire_owned().ok()
    }

    // Only authenticated public controls wait, before ownership resolution.
    // Peers and maintenance never queue behind work that may need them.
    async fn public(
        &self,
        class: Class,
        stopped: impl std::future::Future<Output = ()>,
    ) -> Option<OwnedSemaphorePermit> {
        let permit = self.try_acquire(class);
        if permit.is_some() || class != Class::Control {
            return permit;
        }
        let _waiter = self.control_waiters.try_acquire().ok()?;
        tokio::select! {
            biased;
            _ = stopped => None,
            permit = tokio::time::timeout(std::time::Duration::from_millis(500), self.control.clone().acquire_owned()) => permit.ok()?.ok(),
        }
    }

    fn for_class(&self, class: Class) -> &Arc<Semaphore> {
        match class {
            Class::Control => &self.control,
            Class::Observer => &self.observer,
            Class::Ordinary => &self.ordinary,
        }
    }
}

pub(super) struct Permit {
    permit: Option<OwnedSemaphorePermit>,
    class: Class,
}
impl Drop for Permit {
    fn drop(&mut self) {
        drop(self.permit.take());
        metrics::gauge!("cma_relay_permits_in_use", "class" => self.class.label()).decrement(1.);
    }
}
impl Relay {
    pub(super) fn acquire(&self, class: Class) -> Result<Permit, ()> {
        Permit::record(class, self.pools.try_acquire(class))
    }

    pub(super) async fn acquire_public(&self, class: Class) -> Result<Permit, ()> {
        let permit = self
            .pools
            .public(class, self.coordinator.maintenance_stopped())
            .await;
        Permit::record(class, permit)
    }
}

impl Permit {
    fn record(class: Class, permit: Option<OwnedSemaphorePermit>) -> Result<Self, ()> {
        let Some(permit) = permit else {
            metrics::counter!("cma_relay_refusals_total", "class" => class.label(), "reason" => "slots_exhausted").increment(1);
            return Err(());
        };
        metrics::gauge!("cma_relay_permits_in_use", "class" => class.label()).increment(1.);
        metrics::counter!("cma_relay_acquisitions_total", "class" => class.label()).increment(1);
        Ok(Permit {
            permit: Some(permit),
            class,
        })
    }
}

pub(super) fn refused(observer: bool) -> axum::response::Response {
    use axum::response::IntoResponse;
    if observer {
        layer1_public::rest::HttpProblem::RelayObserverCapacityExhausted
    } else {
        layer1_public::rest::HttpProblem::RelayCapacityExhausted
    }
    .into_response()
}

#[cfg(test)]
impl Relay {
    pub(crate) fn available_test_slots(&self) -> usize {
        self.available_slots(Class::Observer)
    }

    pub(crate) fn available_test_ordinary_slots(&self) -> usize {
        self.available_slots(Class::Ordinary)
    }

    pub(super) fn available_slots(&self, class: Class) -> usize {
        self.pools.available(class)
    }

    pub(super) fn available_control_waiters(&self) -> usize {
        self.pools.control_waiters.available_permits()
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use std::{future::pending, time::Duration};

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
