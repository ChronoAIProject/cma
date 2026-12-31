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
//! The cleanup holds the cancelled session through the server response.
//! Returning its lsid to the driver first lets a late kill interrupt an
//! unrelated operation that has reused the same lsid (11601).
//! Deadline-bounded transactions instead reserve a bounded slot immediately
//! from [`QuarantineCapacity`] and run on an isolated driver client epoch
//! owned by [`QuarantinedSession`] so one owner schedules at most one
//! `killSessions`, returns the `ClientSession` to its isolated pool on
//! definitive safe acknowledgment, and retires that whole isolated client
//! epoch (reclaiming admission capacity immediately) on ambiguous cleanup.

use std::{
    collections::BTreeMap,
    future::Future,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

use super::agent_ownership::admission::{AdmittedSession, MemberPermit};
use super::member_write_diagnostics::CommandTiming;
use mongodb::{
    bson::{doc, Bson, Document},
    error::{Error, Result},
    Client, ClientSession,
};
use tokio::task::JoinHandle;
use tracing::Instrument as _;

use cma_core_store::transaction_terminal::{isolated_pool, quarantine_metrics};
mod quarantine;
#[cfg(test)]
pub(crate) use quarantine::{KillHook, QuarantineCapacityExhausted, DEFAULT_QUARANTINE_CAPACITY};
pub(crate) use quarantine::{QuarantineCapacity, QuarantineScope, QuarantinedSession};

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

#[cfg(test)]
tokio::task_local! {
    static PAUSE_CLEANUP: Arc<tokio::sync::Notify>;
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
    pub(crate) fn new(permit: MemberPermit, session: &GuardedSession) -> Self {
        Self::with_permits(vec![permit], session)
    }

    pub(super) fn with_permit(permit: Option<MemberPermit>, session: &GuardedSession) -> Self {
        Self::with_permits(permit.into_iter().collect(), session)
    }

    pub(crate) fn with_permits(permits: Vec<MemberPermit>, session: &GuardedSession) -> Self {
        Self {
            session_id: session.id().clone(),
            guard: KillOnDrop {
                admitted: Some(session.admitted.get_or_init(Arc::default).clone()),
                permits,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn with_permits_for_test(permits: Vec<MemberPermit>, session_id: Document) -> Self {
        Self {
            session_id,
            guard: KillOnDrop {
                admitted: None,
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
        self.guard.admitted = None;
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
        let guard = TerminalSession::borrow(self).await?;
        // The driver's convenience abort suppresses some command failures.
        let mut timing = CommandTiming::start("driver_abort_transaction", Some(guard.session.id()));
        let result = guard.session.abort_transaction().await;
        if let Some(timing) = &mut timing {
            timing.finish(&result, None);
        }
        guard.disarm();
        result
    }

    async fn commit_guarded(&mut self) -> Result<()> {
        let guard = TerminalSession::borrow(self).await?;
        let mut timing = CommandTiming::start("commit_transaction", Some(guard.session.id()));
        let result = guard.session.commit_transaction().await;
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

struct KillOnDrop {
    admitted: Option<Arc<AdmittedCleanup>>,
    permits: Vec<MemberPermit>,
}

/// The future using the session and the admission guard may be dropped in
/// either order. Only the last owner can release the session or its permits.
#[derive(Default)]
struct AdmittedCleanup {
    session: OnceLock<Box<ClientSession>>,
    permits: OnceLock<Vec<MemberPermit>>,
}

impl Drop for AdmittedCleanup {
    fn drop(&mut self) {
        if let (Some(session), Some(permits)) = (self.session.take(), self.permits.take()) {
            spawn_session_kill(session, permits);
        }
    }
}

/// An outer guard for the first server operation, before the driver can
/// guarantee that dropping the session also aborts the transaction.
pub(crate) struct GuardedSession {
    session: Option<Box<ClientSession>>,
    armed: Option<Document>,
    admitted: OnceLock<Arc<AdmittedCleanup>>,
}

impl GuardedSession {
    pub(super) fn new(session: ClientSession, arm: bool) -> Self {
        Self {
            armed: (arm && !KillOnDrop::covered(&session)).then(|| session.id().clone()),
            session: Some(Box::new(session)),
            admitted: OnceLock::new(),
        }
    }

    pub(super) fn disarm(mut self) -> ClientSession {
        *self.session.take().expect("guard owns session")
    }
}

impl AdmittedSession for GuardedSession {
    type Held = AdmittedTransaction;

    fn hold(permits: Vec<MemberPermit>, session: &Self) -> AdmittedTransaction {
        AdmittedTransaction::with_permits(permits, session)
    }
}

impl From<ClientSession> for GuardedSession {
    fn from(session: ClientSession) -> Self {
        Self::new(session, false)
    }
}

// MongoDB action builders accept impl Into<&mut ClientSession>.
impl<'a> From<&'a mut GuardedSession> for &'a mut ClientSession {
    fn from(session: &'a mut GuardedSession) -> Self {
        session
    }
}

impl std::ops::Deref for GuardedSession {
    type Target = ClientSession;
    fn deref(&self) -> &Self::Target {
        self.session.as_deref().expect("guard owns session")
    }
}

impl std::ops::DerefMut for GuardedSession {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.session.as_deref_mut().expect("guard owns session")
    }
}

impl Drop for GuardedSession {
    fn drop(&mut self) {
        let Some(retained) = self.session.take() else {
            return;
        };
        if let Some(admitted) = self.admitted.take() {
            let _ = admitted.session.set(retained);
        } else if let Some(lsid) = self.armed.take() {
            // A cancelled nested terminal command already owns the original.
            if *retained.id() == lsid {
                spawn_session_kill(retained, Vec::new());
            }
        }
    }
}

/// On cancellation retain the actual session, not just its server identity.
/// Checking out the replacement is local to the driver and sends no command.
pub(super) struct TerminalSession<'a> {
    pub(super) session: &'a mut ClientSession,
    spare: Option<Box<ClientSession>>,
}

impl<'a> TerminalSession<'a> {
    pub(super) async fn borrow(session: &'a mut ClientSession) -> Result<Self> {
        let spare = if KillOnDrop::covered(session) {
            None
        } else {
            Some(Box::new(session.client().start_session().await?))
        };
        Ok(Self { session, spare })
    }
    pub(super) fn disarm(mut self) {
        self.spare = None;
    }
}

impl Drop for TerminalSession<'_> {
    fn drop(&mut self) {
        if let Some(mut retained) = self.spare.take() {
            std::mem::swap(self.session, retained.as_mut());
            spawn_session_kill(retained, Vec::new());
        }
    }
}

impl KillOnDrop {
    fn covered(session: &ClientSession) -> bool {
        // The whole-attempt guard or an owning quarantine scope already owns
        // cancellation for this session.
        ADMITTED_SESSION
            .try_with(|scope| scope.session_id == *session.id())
            .unwrap_or(false)
            || quarantine::session_is_quarantined(session.id())
    }

    fn disarm(mut self) {
        self.admitted = None;
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(admitted) = self.admitted.take() {
            let _ = admitted.permits.set(std::mem::take(&mut self.permits));
        }
    }
}

fn spawn_session_kill(retained: Box<ClientSession>, permits: Vec<MemberPermit>) {
    let client = retained.client();
    let lsid = retained.id().clone();
    let permit_id = permits.first().and_then(MemberPermit::diagnostic_id);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("cancelled transaction terminal command has no runtime to end its session");
        return;
    };
    #[cfg(test)]
    let pause = PAUSE_CLEANUP.try_with(Arc::clone).ok();
    let cleanup = runtime.spawn(
        async move {
            #[cfg(test)]
            if let Some(pause) = pause {
                pause.notified().await;
            }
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
            drop(retained);
            drop(permits);
        }
        .in_current_span(),
    );
    track_cleanup(cleanup);
}

#[cfg(test)]
#[path = "transaction_terminal_tests.rs"]
mod tests;
