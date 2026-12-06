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
//! Deadline-bounded transactions instead use [`QuarantinedSession`] so one
//! owner schedules at most one `killSessions` and holds the `ClientSession`
//! until cleanup settles, preventing `lsid` reuse underneath the kill.

use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::agent_ownership::admission::MemberPermit;
use super::member_write_diagnostics::CommandTiming;
use mongodb::{
    bson::{doc, Document, Timestamp},
    error::Result,
    Client, ClientSession,
};
use tokio::task::JoinHandle;
use tracing::Instrument as _;

/// Bounds the detached `killSessions` so a lost primary cannot pin the task.
const KILL_DEADLINE: Duration = Duration::from_secs(10);

tokio::task_local! {
    static TERMINAL_CLEANUP: Arc<Mutex<Vec<JoinHandle<()>>>>;
    static ADMITTED_SESSION: (Document, Option<u64>);
    static QUARANTINED_SESSION: Document;
}

pub(super) fn admitted_permit_id(session: &Document) -> Option<u64> {
    ADMITTED_SESSION
        .try_with(|(id, permit)| if id == session { *permit } else { None })
        .ok()
        .flatten()
}

pub(super) fn session_is_admitted(session: &Document) -> bool {
    ADMITTED_SESSION
        .try_with(|(id, _)| id == session)
        .unwrap_or(false)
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
        let permit_id = self
            .guard
            .permits
            .first()
            .and_then(MemberPermit::diagnostic_id);
        ADMITTED_SESSION
            .scope((self.session_id.clone(), permit_id), attempt)
            .await
    }

    pub(crate) fn disarm(self) {
        self.guard.disarm();
    }

    fn into_scope_and_permits(mut self) -> ((Document, Option<u64>), Vec<MemberPermit>) {
        let permit_id = self
            .guard
            .permits
            .first()
            .and_then(MemberPermit::diagnostic_id);
        self.guard.armed = None;
        let permits = std::mem::take(&mut self.guard.permits);
        ((self.session_id.clone(), permit_id), permits)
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
    let permit_id = guard.permits.first().and_then(MemberPermit::diagnostic_id);
    let result = ADMITTED_SESSION
        .scope((session_id, permit_id), attempt)
        .await;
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
pub(crate) async fn kill_session(client: &Client, lsid: &Document) -> Result<()> {
    client
        .database("admin")
        .run_command(doc! { "killSessions": [lsid.clone()] })
        .await
        .map(|_| ())
}

fn session_is_quarantined(session: &Document) -> bool {
    QUARANTINED_SESSION
        .try_with(|id| id == session)
        .unwrap_or(false)
}

/// Task-local scope marking a session's cleanup as owned by its paired
/// [`QuarantinedSession`], suppressing duplicate per-command `KillOnDrop`
/// guards in `commit_guarded`, `abort_guarded`, and `abort_with_acknowledgment`.
pub(crate) struct QuarantineScope {
    session_id: Document,
    admitted: Option<(Document, Option<u64>)>,
}

impl QuarantineScope {
    #[inline(never)]
    pub(crate) fn run<T>(self, attempt: impl Future<Output = T>) -> impl Future<Output = T> {
        run_quarantined_boxed(self, Box::pin(attempt))
    }
}

async fn run_quarantined_boxed<T>(
    scope: QuarantineScope,
    attempt: std::pin::Pin<Box<impl Future<Output = T>>>,
) -> T {
    let QuarantineScope {
        session_id,
        admitted,
    } = scope;
    match admitted {
        Some(admitted) => {
            ADMITTED_SESSION
                .scope(admitted, QUARANTINED_SESSION.scope(session_id, attempt))
                .await
        }
        None => QUARANTINED_SESSION.scope(session_id, attempt).await,
    }
}

/// Single cleanup owner for a deadline-bounded MongoDB transaction session.
///
/// Owns both the `ClientSession` and any admitted `MemberPermit`s so at most
/// one `killSessions` command is ever scheduled for the session. Calling
/// [`Self::quarantine`] on timeout immediately releases caller permits while
/// moving the owned `ClientSession` into the single background `killSessions`
/// task so the driver cannot return its `lsid` to the pool until cleanup
/// settles.
pub(crate) struct QuarantinedSession {
    session: Option<ClientSession>,
    permits: Vec<MemberPermit>,
    armed: bool,
}

impl QuarantinedSession {
    pub(crate) fn new(session: ClientSession) -> (Self, QuarantineScope) {
        Self::with_admission(session, None)
    }

    pub(crate) fn with_admission(
        session: ClientSession,
        admission: Option<AdmittedTransaction>,
    ) -> (Self, QuarantineScope) {
        let session_id = session.id().clone();
        let (admitted, permits) = match admission {
            Some(admission) => {
                let (scope, permits) = admission.into_scope_and_permits();
                (Some(scope), permits)
            }
            None => (None, Vec::new()),
        };
        (
            Self {
                session: Some(session),
                permits,
                armed: false,
            },
            QuarantineScope {
                session_id,
                admitted,
            },
        )
    }

    /// Arm drop-time cleanup before starting a server transaction.
    pub(crate) fn arm(&mut self) {
        self.armed = true;
    }

    /// Disarm cleanup after the transaction settles cleanly without timing out.
    pub(crate) fn disarm(&mut self) {
        self.armed = false;
    }

    pub(crate) fn as_mut(&mut self) -> &mut ClientSession {
        self.session
            .as_mut()
            .expect("quarantined session still owned by caller")
    }

    pub(crate) fn operation_time(&self) -> Option<Timestamp> {
        self.session
            .as_ref()
            .and_then(ClientSession::operation_time)
    }

    /// Release caller permits immediately and quarantine `ClientSession` in one
    /// background `killSessions` task until cleanup settles.
    pub(crate) fn quarantine(&mut self) {
        self.armed = false;
        let permit_id = self.permits.first().and_then(MemberPermit::diagnostic_id);
        self.permits.clear();
        self.spawn_kill(Vec::new(), permit_id);
    }

    fn spawn_kill(&mut self, permits: Vec<MemberPermit>, permit_id: Option<u64>) {
        if let Some(session) = self.session.take() {
            let client = session.client();
            let lsid = session.id().clone();
            spawn_session_kill(client, lsid, Some(session), permits, permit_id);
        }
    }
}

impl Drop for QuarantinedSession {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let permits = std::mem::take(&mut self.permits);
        let permit_id = permits.first().and_then(MemberPermit::diagnostic_id);
        self.spawn_kill(permits, permit_id);
    }
}

pub(super) struct KillOnDrop {
    armed: Option<(Client, Document)>,
    permits: Vec<MemberPermit>,
}

impl KillOnDrop {
    pub(super) fn arm(session: &ClientSession) -> Self {
        // The whole-attempt guard or an owning quarantine scope already owns
        // cancellation for this session.
        let covered = session_is_admitted(session.id()) || session_is_quarantined(session.id());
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
        spawn_session_kill(client, lsid, None, permits, permit_id);
    }
}

fn spawn_session_kill(
    client: Client,
    lsid: Document,
    quarantined: Option<ClientSession>,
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
            drop(quarantined);
            drop(permits);
        }
        .in_current_span(),
    );
    track_cleanup(cleanup);
}

#[cfg(test)]
#[path = "transaction_terminal_tests.rs"]
mod tests;
