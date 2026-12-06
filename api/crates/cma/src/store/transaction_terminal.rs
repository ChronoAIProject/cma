//! Commit and abort that a cancelled caller cannot strand (#3288).
//!
//! The driver records a transaction as committed or aborted before it sends
//! `commitTransaction` or `abortTransaction`. If the future is dropped during
//! that send, for example while it waits for a pooled connection, session drop
//! sees a finished transaction and only returns the server session to the
//! pool. The server transaction then keeps its write locks until that session
//! is reused or the server's transaction lifetime expires.
//!
//! These wrappers arm a guard for the duration of the terminal command. A
//! guard dropped before the command completes ends the server session with
//! `killSessions`, which aborts its open transaction and releases its locks. A
//! dropped commit was already of unknown outcome to its caller; killing the
//! session resolves it to either committed or aborted.
//!
//! The kill runs on the session's own client on purpose: its implicit session
//! takes the cancelled lsid back off the LIFO pool, so no other operation can
//! reuse that lsid while the kill is in flight. A same-client operation may
//! still take the lsid first, before the kill checks out a session: a
//! transaction or retryable write then aborts the stranded transaction with
//! its newer txnNumber, while a plain read does not. Either way the late kill
//! interrupts that one operation once (11601), which its caller sees as an
//! ordinary store failure. Closing that window for unowned drops needs the
//! driver to send the terminal command from its own drop path (#3288).
//! Deadline-bounded transactions instead reserve a bounded slot immediately
//! from [`QuarantineCapacity`] and run on an isolated driver client epoch
//! owned by [`QuarantinedSession`] so one owner schedules at most one
//! `killSessions`, returns the `ClientSession` to its isolated pool on
//! definitive safe acknowledgment, and retires that whole isolated client
//! epoch (reclaiming admission capacity immediately) on ambiguous cleanup.

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::agent_ownership::admission::MemberPermit;
use super::member_write_diagnostics::CommandTiming;
use mongodb::{
    bson::{doc, Bson, Document},
    error::{Error, Result},
    Client, ClientSession,
};
use tokio::task::JoinHandle;
use tracing::Instrument as _;

mod isolated_pool;
mod quarantine;
mod quarantine_metrics;
#[cfg(test)]
pub(crate) use quarantine::{KillHook, DEFAULT_QUARANTINE_CAPACITY};
pub(crate) use quarantine::{
    QuarantineCapacity, QuarantineCapacityExhausted, QuarantineScope, QuarantinedSession,
};

/// Bounds the detached `killSessions` so a lost primary cannot pin the task.
const KILL_DEADLINE: Duration = Duration::from_secs(10);

struct AdmittedScope {
    session_id: Document,
    first_permit_id: Option<u64>,
    members: BTreeMap<String, Option<u64>>,
}

impl AdmittedScope {
    fn from_permits(session_id: Document, permits: &[MemberPermit]) -> Self {
        Self {
            session_id,
            first_permit_id: permits.first().and_then(MemberPermit::diagnostic_id),
            members: permits
                .iter()
                .map(|permit| (permit.member().to_owned(), permit.diagnostic_id()))
                .collect(),
        }
    }
}

tokio::task_local! {
    static TERMINAL_CLEANUP: Arc<Mutex<Vec<JoinHandle<()>>>>;
    static ADMITTED_SESSION: AdmittedScope;
}

pub(super) fn admitted_permit_id(session: &Document) -> Option<u64> {
    ADMITTED_SESSION
        .try_with(|scope| {
            if scope.session_id == *session {
                scope.first_permit_id
            } else {
                None
            }
        })
        .ok()
        .flatten()
}

pub(super) fn admitted_permit_id_for_member(session: &Document, member: &str) -> Option<u64> {
    ADMITTED_SESSION
        .try_with(|scope| {
            if scope.session_id == *session {
                scope.members.get(member).copied().flatten()
            } else {
                None
            }
        })
        .ok()
        .flatten()
}

pub(super) fn session_is_admitted_for(session: &Document, member: &str) -> bool {
    ADMITTED_SESSION
        .try_with(|scope| scope.session_id == *session && scope.members.contains_key(member))
        .unwrap_or(false)
}

pub(super) fn session_has_mismatched_member_permit(session: &Document, member: &str) -> bool {
    ADMITTED_SESSION
        .try_with(|scope| {
            scope.session_id == *session
                && !scope.members.is_empty()
                && !scope.members.contains_key(member)
        })
        .unwrap_or(false)
}

#[cfg(test)]
pub(super) async fn scope_permits_for_test<T>(
    session_id: Document,
    permits: &[MemberPermit],
    attempt: impl Future<Output = T>,
) -> T {
    ADMITTED_SESSION
        .scope(AdmittedScope::from_permits(session_id, permits), attempt)
        .await
}

/// An admitted attempt keeps its slot through session cleanup if its caller
/// is cancelled during a transaction command, including commit and abort.
pub(crate) struct AdmittedTransaction {
    session_id: Document,
    guard: KillOnDrop,
}

impl AdmittedTransaction {
    pub(crate) fn new(permit: MemberPermit, session: &ClientSession) -> Self {
        Self::with_permits(vec![permit], session)
    }

    pub(super) fn with_permit(permit: Option<MemberPermit>, session: &ClientSession) -> Self {
        Self::with_permits(permit.into_iter().collect(), session)
    }

    pub(crate) fn with_permits(permits: Vec<MemberPermit>, session: &ClientSession) -> Self {
        Self {
            session_id: session.id().clone(),
            guard: KillOnDrop {
                armed: Some((session.client(), session.id().clone())),
                permits,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn with_permits_for_test(permits: Vec<MemberPermit>, session_id: Document) -> Self {
        Self {
            session_id,
            guard: KillOnDrop {
                armed: None,
                permits,
            },
        }
    }

    pub(crate) async fn scope<T>(&self, attempt: impl Future<Output = T>) -> T {
        let scope = AdmittedScope::from_permits(self.session_id.clone(), &self.guard.permits);
        ADMITTED_SESSION.scope(scope, attempt).await
    }

    pub(crate) fn disarm(self) {
        self.guard.disarm();
    }

    fn into_scope_and_permits(mut self) -> (AdmittedScope, Vec<MemberPermit>) {
        let scope = AdmittedScope::from_permits(self.session_id.clone(), &self.guard.permits);
        self.guard.armed = None;
        let permits = std::mem::take(&mut self.guard.permits);
        (scope, permits)
    }
}

#[inline(never)]
pub(crate) fn box_future<F: Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(make())
}

#[inline(never)]
pub(crate) fn with_member_permit<T>(
    admission: Option<AdmittedTransaction>,
    attempt: impl Future<Output = T>,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(attempt), |_| true)
}

#[inline(never)]
pub(crate) fn run_admitted<T, F: Future<Output = T>>(
    admission: Option<AdmittedTransaction>,
    make: impl FnOnce() -> F,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(make()), |_| true)
}

#[inline(never)]
pub(super) fn with_member_permit_until_settled<T>(
    admission: Option<AdmittedTransaction>,
    attempt: impl Future<Output = T>,
    settled: impl FnOnce(&T) -> bool,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(attempt), settled)
}

#[inline(never)]
pub(super) fn run_admitted_until_settled<T, F: Future<Output = T>>(
    admission: Option<AdmittedTransaction>,
    make: impl FnOnce() -> F,
    settled: impl FnOnce(&T) -> bool,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(make()), settled)
}

async fn run_admitted_boxed<T>(
    admission: Option<AdmittedTransaction>,
    attempt: std::pin::Pin<Box<impl Future<Output = T>>>,
    settled: impl FnOnce(&T) -> bool,
) -> T {
    let Some(AdmittedTransaction { session_id, guard }) = admission else {
        return attempt.await;
    };
    let scope = AdmittedScope::from_permits(session_id, &guard.permits);
    let result = ADMITTED_SESSION.scope(scope, attempt).await;
    if settled(&result) {
        guard.disarm();
    }
    result
}

/// Hold the worker until the cleanup spawned by a cancelled terminal command
/// exits. Other callers keep the existing bounded background cleanup.
pub(super) async fn join_cleanup<T>(operation: impl Future<Output = T>) -> T {
    let cleanups = Arc::new(Mutex::new(Vec::new()));
    let result = TERMINAL_CLEANUP.scope(cleanups.clone(), operation).await;
    let tasks = std::mem::take(&mut *cleanups.lock().expect("terminal cleanup lock"));
    for task in tasks {
        task.await.expect("terminal cleanup task joined");
    }
    result
}

fn track_cleanup(cleanup: JoinHandle<()>) {
    let _ = TERMINAL_CLEANUP.try_with(|tasks| {
        tasks.lock().expect("terminal cleanup lock").push(cleanup);
    });
}

/// Guarded terminal commands for every store transaction.
pub(crate) trait GuardedTerminal {
    /// `abort_transaction`, ending the server session if cancelled mid-send.
    fn abort_guarded(&mut self) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `commit_transaction`, ending the server session if cancelled mid-send.
    fn commit_guarded(&mut self) -> impl std::future::Future<Output = Result<()>> + Send;
}

#[allow(clippy::disallowed_methods)]
impl GuardedTerminal for ClientSession {
    async fn abort_guarded(&mut self) -> Result<()> {
        let guard = KillOnDrop::arm(self);
        // The driver's convenience abort suppresses some command failures.
        let mut timing = CommandTiming::start("driver_abort_transaction", Some(self.id()));
        let result = self.abort_transaction().await;
        if let Some(timing) = &mut timing {
            timing.finish(&result, None);
        }
        guard.disarm();
        result
    }

    async fn commit_guarded(&mut self) -> Result<()> {
        let guard = KillOnDrop::arm(self);
        let mut timing = CommandTiming::start("commit_transaction", Some(self.id()));
        let result = self.commit_transaction().await;
        if let Some(timing) = &mut timing {
            timing.finish(&result, None);
        }
        guard.disarm();
        result
    }
}

/// Ends `lsid`'s server session, aborting any transaction it still holds.
/// Users may end their own sessions without an additional privilege.
/// Returns `Ok(())` only on a definitively acknowledged server reply.
pub(crate) async fn kill_session(client: &Client, lsid: &Document) -> Result<()> {
    let reply = client
        .database("admin")
        .run_command(doc! { "killSessions": [lsid.clone()] })
        .await?;
    if acknowledged_kill_reply(&reply) {
        return Ok(());
    }
    Err(Error::custom("killSessions acknowledgment is uncertain"))
}

fn acknowledged_kill_reply(reply: &Document) -> bool {
    !reply.contains_key("writeConcernError")
        && !reply.contains_key("errorLabels")
        && (matches!(reply.get("ok"), Some(Bson::Int32(1) | Bson::Int64(1)))
            || matches!(reply.get("ok"), Some(Bson::Double(value)) if *value == 1.0))
}

pub(super) struct KillOnDrop {
    armed: Option<(Client, Document)>,
    permits: Vec<MemberPermit>,
}

impl KillOnDrop {
    pub(super) fn arm(session: &ClientSession) -> Self {
        // The whole-attempt guard or an owning quarantine scope already owns
        // cancellation for this session.
        let covered = ADMITTED_SESSION
            .try_with(|scope| scope.session_id == *session.id())
            .unwrap_or(false)
            || quarantine::session_is_quarantined(session.id());
        Self {
            armed: (!covered).then(|| (session.client(), session.id().clone())),
            permits: Vec::new(),
        }
    }

    pub(super) fn disarm(mut self) {
        self.armed = None;
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let Some((client, lsid)) = self.armed.take() else {
            return;
        };
        let permits = std::mem::take(&mut self.permits);
        let permit_id = permits.first().and_then(MemberPermit::diagnostic_id);
        spawn_unowned_session_kill(client, lsid, permits, permit_id);
    }
}

fn spawn_unowned_session_kill(
    client: Client,
    lsid: Document,
    permits: Vec<MemberPermit>,
    permit_id: Option<u64>,
) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("cancelled transaction terminal command has no runtime to end its session");
        return;
    };
    let cleanup = runtime.spawn(
        async move {
            let mut timing = CommandTiming::start("kill_session", Some(&lsid));
            if let Some(timing) = &mut timing {
                timing.set_permit(permit_id);
            }
            let result = tokio::time::timeout(KILL_DEADLINE, kill_session(&client, &lsid)).await;
            if let Some(timing) = &mut timing {
                match &result {
                    Ok(result) => timing.finish(result, None),
                    Err(_) => timing.deadline(),
                }
            }
            match result {
                Ok(Ok(())) => {
                    tracing::debug!("ended the session of a cancelled terminal command")
                }
                Ok(Err(error)) => tracing::warn!(
                    %error,
                    "cancelled transaction terminal command could not end its session"
                ),
                Err(_) => tracing::warn!(
                    "ending the session of a cancelled terminal command exceeded its deadline"
                ),
            }
            drop(permits);
        }
        .in_current_span(),
    );
    track_cleanup(cleanup);
}

#[cfg(test)]
#[path = "transaction_terminal_tests.rs"]
mod tests;
