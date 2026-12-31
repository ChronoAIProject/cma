//! Desktop authority is separate from Agent-manager ownership. A fixed durable
//! floor survives receiver boots and cannot be reset by changing runtime handles.
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use cma_runtime::desktop_admission::{
    desktop_deadline_current, desktop_live_floor, desktop_owner_scope, same_desktop_session,
    DesktopReceiverIdentity, DesktopSession,
};
use cma_runtime::desktop_custody::{
    desktop_floor_write_required, desktop_initial_custody, desktop_observe_custody,
    desktop_retained_custody, DesktopFloor,
};
use cma_runtime::desktop_floor_observation::{
    desktop_registration, desktop_registration_owner, floor_state_after_write, poison_floor_state,
    DesktopRegistration, FloorStateAfterWrite,
};
use cma_runtime_wire::desktop_ownership::wire::DesktopChallengeRequest;
use cma_runtime_wire::desktop_ownership::DesktopOwnership;
use tokio::{sync::watch, task::JoinSet, time::Instant};

use crate::failure::{Result, RuntimeError};

mod control;
mod persistence;
mod session;
pub(crate) use session::Session;

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub sandbox: String,
    pub generation: u64,
    pub home: Option<String>,
    pub boot: String,
}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    receiver: Identity,
    owner: DesktopOwnership,
    retired: bool,
}

impl Record {
    // formal: no decision — Borrow the exact durable record fields.
    fn observed(&self) -> DesktopFloor<'_> {
        DesktopFloor {
            format: self.version,
            receiver: self.receiver.coordinates(),
            owner: desktop_session(&self.owner),
            issued_ms: self.owner.issued_at_ms,
            expires_ms: self.owner.expires_at_ms,
            retired: self.retired,
        }
    }
}

struct Challenge {
    request: DesktopChallengeRequest,
    deadline: Instant,
}

struct State {
    record: Option<Record>,
    poisoned: bool,
    legacy_closed: bool,
    deadline: Option<Instant>,
    revision: u64,
    reserved: bool,
    challenges: BTreeMap<String, Challenge>,
}

pub(crate) struct DesktopReceiver {
    pub(crate) controls: Arc<tokio::sync::Semaphore>,
    identity: Identity,
    root: PathBuf,
    state: Mutex<State>,
    // This mutex serializes admissions and draining. Join handles never leave
    // this set while a caller waits, so cancellation cannot detach old I/O.
    tasks: tokio::sync::Mutex<JoinSet<()>>,
    changed: watch::Sender<()>,
    #[cfg(test)]
    persisted: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    custody_reads: std::sync::atomic::AtomicUsize,
}

impl DesktopReceiver {
    // formal: core — Load and apply the checked initial durable floor state. | desktop_custody::desktop_initial_custody
    pub(crate) fn new(root: PathBuf, identity: Identity) -> Arc<Self> {
        let initial = desktop_initial_custody(persistence::load(&root).map_err(|_| ()));
        Arc::new(Self {
            controls: Arc::new(tokio::sync::Semaphore::new(16)),
            identity,
            root,
            state: Mutex::new(State {
                legacy_closed: initial.legacy_closed,
                record: initial.record,
                poisoned: initial.poisoned,
                deadline: None,
                revision: 0,
                reserved: false,
                challenges: BTreeMap::new(),
            }),
            tasks: tokio::sync::Mutex::new(JoinSet::new()),
            changed: watch::channel(()).0,
            #[cfg(test)]
            persisted: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            custody_reads: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    #[cfg(test)]
    pub(crate) async fn stop_fixture(&self) {
        self.poison(&mut self.state.lock().unwrap());
        while self.tasks.lock().await.join_next().await.is_some() {}
    }

    // formal: core — Observe and apply the checked retained floor disposition. | desktop_custody::desktop_retained_custody
    fn verify(&self, state: &mut State) -> Result<()> {
        if !desktop_observe_custody(state.poisoned) {
            return Err(unavailable());
        }
        #[cfg(test)]
        self.custody_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // Detect missing/corrupt/changed custody on subsequent control calls.
        let loaded = persistence::load(&self.root);
        if !desktop_retained_custody(
            state.record.as_ref().map(Record::observed),
            loaded
                .as_ref()
                .map(|loaded| loaded.as_ref().map(Record::observed))
                .map_err(|_| ()),
        ) {
            self.poison(state);
            return Err(unavailable());
        }
        Ok(())
    }

    fn poison(&self, state: &mut State) {
        let plan = poison_floor_state();
        state.poisoned = plan.poisoned;
        state.legacy_closed = plan.legacy_closed;
        state.deadline = plan.deadline;
        state.challenges.clear();
        self.changed.send_replace(());
    }

    // formal: core — Verify custody, perform the required write and apply its checked result. | desktop_floor_observation::floor_state_after_write
    fn persist(&self, state: &mut State, record: Record) -> Result<()> {
        // The supervisor is the sole writer under this state lock. Every
        // transition compares the retained floor; never repair custody loss.
        self.verify(state)?;
        // Stream completion and explicit revoke may retire the same owner.
        // Equality avoids a second sync only after checking durable custody.
        if !desktop_floor_write_required(
            state.record.as_ref().map(Record::observed),
            record.observed(),
        ) {
            return Ok(());
        }
        match floor_state_after_write(persistence::save(&self.root, &record), record) {
            FloorStateAfterWrite::Poison => {
                self.poison(state);
                return Err(unavailable());
            }
            FloorStateAfterWrite::Commit { record, legacy_closed } => {
                #[cfg(test)]
                self.persisted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                state.record = Some(record);
                state.legacy_closed = legacy_closed;
            }
        }
        Ok(())
    }

    // formal: core — Validate the wire value, apply the checked Sandbox and boot scope, and return the existing refusal. | desktop_admission::desktop_owner_scope
    fn check_owner(&self, owner: &DesktopOwnership) -> Result<()> {
        owner.validate().map_err(|_| refused())?;
        if !desktop_owner_scope(desktop_session(owner), self.identity.coordinates()) {
            return Err(refused());
        }
        Ok(())
    }

    // formal: core — Apply the poison gate, observed lease time and checked retained owner. | desktop_admission::desktop_live_floor
    fn live(&self, state: &State, owner: &DesktopOwnership) -> bool {
        desktop_observe_custody(state.poisoned)
            && desktop_deadline_current(state.deadline.and_then(remaining_ns))
            && desktop_live_floor(
                state.record.as_ref().map(|record| {
                    (
                        record.receiver.coordinates(),
                        desktop_session(&record.owner),
                        record.retired,
                    )
                }),
                self.identity.coordinates(),
                desktop_session(owner),
            )
    }

    // formal: core — Verify and reserve the exact requested owner under its admission locks. | desktop_floor_observation::desktop_registration
    pub(crate) async fn register<F, Fut>(
        self: &Arc<Self>,
        owner: Option<DesktopOwnership>,
        operation: F,
    ) -> Result<()>
    where
        F: FnOnce(Session) -> Fut,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let Ok(owner) = desktop_registration_owner(owner) else {
            tracing::debug!(reason = "ownerless", "desktop admission refused");
            return Err(refused());
        };
        let mut tasks = self.tasks.lock().await;
        while tasks.try_join_next().is_some() {}
        let mut state = self.state.lock().unwrap();
        self.verify(&mut state)?;
        self.check_owner(&owner)?;
        if !self.live(&state, &owner) {
            return Err(refused());
        }
        let DesktopRegistration::Reserve { owner, revision } =
            desktop_registration(Some(owner), state.revision, state.reserved)
        else {
            return Err(refused());
        };
        state.reserved = true;
        let session = Session {
            receiver: self.clone(),
            revision,
            owner: Some(owner),
        };
        let finish = session.clone();
        let future = operation(session);
        tasks.spawn(async move {
            let _finish = session::Finish(finish);
            future.await;
        });
        Ok(())
    }
}

// formal: core — Project the wire session keys and apply the checked equality. | desktop_admission::same_desktop_session
fn same_session(left: &DesktopOwnership, right: &DesktopOwnership) -> bool {
    same_desktop_session(desktop_session(left), desktop_session(right))
}

impl Identity {
    // formal: no decision — Borrow the four receiver coordinates unchanged.
    fn coordinates(&self) -> DesktopReceiverIdentity<'_> {
        DesktopReceiverIdentity {
            sandbox: &self.sandbox,
            generation: self.generation,
            home: self.home.as_deref(),
            boot: &self.boot,
        }
    }
}

// formal: no decision — Borrow the complete session key from the wire ownership record.
fn desktop_session(owner: &DesktopOwnership) -> DesktopSession<'_> {
    DesktopSession {
        sandbox: &owner.sandbox_id,
        runtime: &owner.runtime_id,
        boot: owner.boot_id.as_deref(),
        session: &owner.session_id,
        epoch: owner.epoch,
    }
}

// formal: no decision — Take one monotonic clock observation and convert the duration to nanoseconds.
fn remaining_ns(until: Instant) -> Option<u128> {
    until
        .checked_duration_since(Instant::now())
        .map(|remaining| remaining.as_nanos())
}

fn refused() -> RuntimeError {
    RuntimeError::rejected(
        "desktop_ownership_stale",
        "desktop authority is absent, stale or expired",
    )
}

fn unavailable() -> RuntimeError {
    RuntimeError::unavailable(
        "desktop_ownership_unavailable",
        "desktop custody cannot be established",
    )
}

#[cfg(test)]
mod tests;
