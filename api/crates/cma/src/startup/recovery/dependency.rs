//! Coalesce connectivity loss into the existing readiness monitor.
use mongodb::{
    error::{Error, ErrorKind},
    event::{sdam::SdamEvent, EventHandler},
    options::ClientOptions,
};
use std::{
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{sync::Notify, time::Instant};

#[derive(Clone, Default)]
pub(crate) struct Dependency(Arc<State>);

struct State {
    observation: Mutex<Observation>,
    probe: Notify,
    database: Option<mongodb::Database>,
    fatal: tokio::sync::watch::Sender<bool>,
}

#[derive(Default)]
struct Observation {
    checked: Option<Instant>,
    lost: Option<Instant>,
    typed_outage: bool,
    startup_io_failure: bool,
    manager: Weak<crate::agent_manager::AgentManager>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            observation: Mutex::default(),
            probe: Notify::new(),
            database: None,
            fatal: tokio::sync::watch::channel(false).0,
        }
    }
}

tokio::task_local! {
    pub(crate) static OBSERVE: Dependency;
    pub(super) static SERVING: Dependency;
}

impl Dependency {
    pub(super) fn with_database(database: mongodb::Database) -> Self {
        Self(Arc::new(State {
            database: Some(database),
            ..State::default()
        }))
    }

    pub(crate) fn readiness_database() -> Option<mongodb::Database> {
        OBSERVE
            .try_with(|dependency| dependency.0.database.clone())
            .ok()
            .flatten()
    }

    pub(crate) fn current() -> Option<Self> {
        OBSERVE.try_with(Clone::clone).ok()
    }

    pub(crate) fn attach(options: &mut ClientOptions) {
        let Some(dependency) = Self::current() else {
            return;
        };
        options.sdam_event_handler = Some(EventHandler::callback(move |event| {
            if let SdamEvent::TopologyDescriptionChanged(event) = event {
                if event.new_description.compatibility_error().is_some() {
                    dependency.incompatible();
                } else if event.previous_description.has_writable_server()
                    && !event.new_description.has_writable_server()
                {
                    dependency.connectivity_lost();
                }
            }
        }));
    }

    pub(super) fn track(&self, manager: &Arc<crate::agent_manager::AgentManager>) {
        let mut observation = self.0.observation.lock().unwrap();
        observation.manager = Arc::downgrade(manager);
        if observation.lost.is_some() {
            manager.coordinator.hold_new_ownership(true);
        }
    }

    pub(crate) fn connectivity_lost(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        observation.lost = Some(Instant::now());
        observation.typed_outage = true;
        if let Some(manager) = observation.manager.upgrade() {
            manager.coordinator.hold_new_ownership(true);
        }
        self.0.probe.notify_one();
    }

    fn probe_failed(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        if observation
            .lost
            .is_none_or(|lost| observation.checked.is_some_and(|checked| checked >= lost))
        {
            observation.lost = Some(Instant::now());
            if let Some(manager) = observation.manager.upgrade() {
                manager.coordinator.hold_new_ownership(true);
            }
        }
    }

    pub(crate) fn checked(&self, started: Instant, success: bool) {
        if success {
            self.0.observation.lock().unwrap().checked = Some(started);
            self.refresh_ownership_gate();
        } else {
            self.probe_failed();
        }
    }

    pub(crate) async fn probe_requested(&self) {
        self.0.probe.notified().await;
    }

    pub(super) fn available(&self) -> bool {
        let observation = self.0.observation.lock().unwrap();
        !self.has_failed() && observation.available()
    }

    pub(crate) fn refresh_ownership_gate(&self) {
        let mut observation = self.0.observation.lock().unwrap();
        let available = !*self.0.fatal.borrow() && observation.available();
        if let Some(manager) = observation.manager.upgrade() {
            manager.coordinator.hold_new_ownership(!available);
        }
        if available {
            observation.lost = None;
            observation.typed_outage = false;
        }
    }

    pub(super) fn waiting_for_connectivity(&self) -> bool {
        self.0.observation.lock().unwrap().typed_outage
    }

    pub(crate) fn incompatible(&self) {
        self.0.fatal.send_replace(true);
        self.connectivity_lost();
    }

    pub(super) async fn failed(&self) {
        crate::shutdown::signalled(self.0.fatal.subscribe()).await;
    }

    pub(super) fn has_failed(&self) -> bool {
        *self.0.fatal.borrow()
    }

    pub(super) fn lost_since(&self) -> Option<Instant> {
        self.0.observation.lock().unwrap().lost
    }

    pub(super) fn startup_failed_temporarily(&self) -> bool {
        let state = self.0.observation.lock().unwrap();
        state.startup_io_failure && !*self.0.fatal.borrow()
    }
}

impl Observation {
    fn available(&self) -> bool {
        self.checked.is_some_and(|checked| {
            checked.elapsed() < Duration::from_secs(5)
                && self.lost.is_none_or(|lost| {
                    checked >= lost
                        && self
                            .manager
                            .upgrade()
                            .is_none_or(|manager| manager.confirmed_since(lost))
                })
        })
    }
}

/// Record a typed driver failure at an error boundary before public store
/// errors erase the driver's kind. The scope exists only during startup.
pub(crate) fn observe_mongo_startup_error(error: &Error) {
    if let Some(dependency) = Dependency::current() {
        dependency.0.observation.lock().unwrap().startup_io_failure = temporary(error);
    }
}

pub(crate) fn observe_mongo_request_error(error: &Error) {
    let _ = SERVING.try_with(|dependency| {
        // A command timeout could be a slow query. Confirm through the same
        // probe before treating that case as deployment-wide unavailability.
        if matches!(error.kind.as_ref(), ErrorKind::Io(error) if error.kind() == std::io::ErrorKind::TimedOut) {
            dependency.0.probe.notify_one();
        } else if temporary(error) {
            dependency.connectivity_lost();
        }
    });
}

pub(crate) fn temporary(error: &Error) -> bool {
    match error.kind.as_ref() {
        ErrorKind::ServerSelection { .. } | ErrorKind::ConnectionPoolCleared { .. } => true,
        ErrorKind::Io(error) => matches!(
            error.kind(),
            std::io::ErrorKind::ConnectionAborted
                | std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::ConnectionReset
                | std::io::ErrorKind::BrokenPipe
                | std::io::ErrorKind::TimedOut
                | std::io::ErrorKind::UnexpectedEof
        ),
        // Primary changes can arrive as command errors before SDAM updates.
        ErrorKind::Command(error) => {
            matches!(error.code, 91 | 189 | 10107 | 11600 | 11602 | 13435 | 13436)
        }
        _ => false,
    }
}
