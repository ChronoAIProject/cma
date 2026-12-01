//! Relay request classes retain independent permits through response completion.
use super::*;
use crate::config::RelayCapacityConfig;
use tokio::sync::OwnedSemaphorePermit;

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
    observer: Arc<Semaphore>,
    ordinary: Arc<Semaphore>,
}

impl Pools {
    pub(super) fn new(capacity: RelayCapacityConfig) -> Self {
        Self {
            control: Arc::new(Semaphore::new(capacity.control_limit)),
            observer: Arc::new(Semaphore::new(capacity.observer_limit)),
            ordinary: Arc::new(Semaphore::new(capacity.ordinary_limit)),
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
        let Ok(permit) = self.pools.for_class(class).clone().try_acquire_owned() else {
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

    pub(crate) fn hold_fixture_ordinary_body_budget(&self) -> OwnedSemaphorePermit {
        self.body_budget
            .clone()
            .try_acquire_many_owned(self.body_budget.available_permits() as u32)
            .unwrap()
    }

    pub(crate) fn hold_fixture_control_body_budget(&self) -> OwnedSemaphorePermit {
        self.control_body_budget
            .clone()
            .try_acquire_many_owned(MAX_BUFFERED_BODY_BYTES as u32)
            .unwrap()
    }

    pub(crate) fn fixture_body_capacity(&self) -> [usize; 3] {
        [
            self.body_budget.available_permits(),
            self.control_body_budget.available_permits(),
            self.run_classification_budget.available_permits(),
        ]
    }

    pub(crate) fn available_test_ordinary_slots(&self) -> usize {
        self.available_slots(Class::Ordinary)
    }

    pub(super) fn available_slots(&self, class: Class) -> usize {
        self.pools.for_class(class).available_permits()
    }
}
