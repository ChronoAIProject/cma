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

use super::command_timing::CommandTiming;
use super::quarantine;
use super::terminal_rules::{
    admission_cleanup, admitted_permit, cleanup_covered, guard_arming, guard_release,
    member_admitted, member_mismatched, MemberAdmission, SessionRelease,
};
use cma_kit_mongo::transactions::acknowledged_abort_reply;
use cma_operation_runner::agent_ownership::member_admission::{AdmittedSession, MemberPermit};
use mongodb::{
    bson::{doc, Document},
    error::{Error, Result},
    Client, ClientSession,
};
use tokio::task::JoinHandle;
use tracing::Instrument as _;

/// A member admission that a transaction holds until its session is settled.
/// Dropping it lets the next writer of that member proceed.
pub trait SessionPermit: Send + Sync + 'static {
    fn member(&self) -> &str;
    fn diagnostic_id(&self) -> Option<u64>;
}

impl SessionPermit for MemberPermit {
    // formal: no decision — Borrow the admitted member's name.
    fn member(&self) -> &str {
        MemberPermit::member(self)
    }

    // formal: no decision — Return the diagnostic number of the admission.
    fn diagnostic_id(&self) -> Option<u64> {
        MemberPermit::diagnostic_id(self)
    }
}

pub(super) type HeldPermit = Box<dyn SessionPermit>;

// formal: no decision — Box each admission in its original order.
fn held<P: SessionPermit>(permits: Vec<P>) -> Vec<HeldPermit> {
    permits
        .into_iter()
        .map(|permit| Box::new(permit) as HeldPermit)
        .collect()
}

// formal: no decision — Read the diagnostic number of the first admission.
pub(super) fn first_permit_id(permits: &[HeldPermit]) -> Option<u64> {
    permits.first().and_then(|permit| permit.diagnostic_id())
}

/// Bounds the detached `killSessions` so a lost primary cannot pin the task.
pub(super) const KILL_DEADLINE: Duration = Duration::from_secs(10);

pub(super) struct AdmittedScope {
    session_id: Document,
    first_permit_id: Option<u64>,
    members: BTreeMap<String, Option<u64>>,
}

impl AdmittedScope {
    // formal: no decision — Record the session with every admitted member and its number.
    fn describe<'a>(
        session_id: Document,
        permits: impl Iterator<Item = &'a dyn SessionPermit>,
    ) -> Self {
        let mut permits = permits.peekable();
        Self {
            session_id,
            first_permit_id: permits.peek().and_then(|permit| permit.diagnostic_id()),
            members: permits
                .map(|permit| (permit.member().to_owned(), permit.diagnostic_id()))
                .collect(),
        }
    }

    // formal: no decision — Describe the admissions a transaction holds.
    fn from_permits(session_id: Document, permits: &[HeldPermit]) -> Self {
        Self::describe(session_id, permits.iter().map(|permit| permit.as_ref()))
    }

    // formal: no decision — Compare the session and look up the member in the admitted set.
    fn evidence(&self, session: &Document, member: &str) -> MemberAdmission {
        MemberAdmission {
            same_session: self.session_id == *session,
            any_member: !self.members.is_empty(),
            this_member: self.members.contains_key(member),
        }
    }
}

tokio::task_local! {
    /// Cleanup tasks of the caller that joins them before it exits.
    #[doc(hidden)]
    pub static TERMINAL_CLEANUP: Arc<Mutex<Vec<JoinHandle<()>>>>;
    pub(super) static ADMITTED_SESSION: AdmittedScope;
    /// Tests hold a cleanup here; no production caller enters this scope.
    #[doc(hidden)]
    pub static PAUSE_CLEANUP: Arc<tokio::sync::Notify>;
}

// formal: core — Return the first permit number only for the admitted session. | tokio task local | The caller's task owns the admission scope. | transaction_terminal::terminal_rules::admitted_permit
pub fn admitted_permit_id(session: &Document) -> Option<u64> {
    ADMITTED_SESSION
        .try_with(|scope| admitted_permit(scope.session_id == *session, scope.first_permit_id))
        .ok()
        .flatten()
}

// formal: core — Return a member's permit number only for the admitted session. | tokio task local and BTreeMap | The scope maps each admitted member to its number. | transaction_terminal::terminal_rules::admitted_permit
pub fn admitted_permit_id_for_member(session: &Document, member: &str) -> Option<u64> {
    ADMITTED_SESSION
        .try_with(|scope| {
            admitted_permit(
                scope.session_id == *session,
                scope.members.get(member).copied().flatten(),
            )
        })
        .ok()
        .flatten()
}

// formal: core — Admit a member only on its own admitted session. | tokio task local | No admission scope means no admission. | transaction_terminal::terminal_rules::member_admitted
pub fn session_is_admitted_for(session: &Document, member: &str) -> bool {
    ADMITTED_SESSION
        .try_with(|scope| member_admitted(&scope.evidence(session, member)))
        .unwrap_or(false)
}

// formal: core — Report a mismatch only when the session's admission names other members. | tokio task local | No admission scope means no mismatch. | transaction_terminal::terminal_rules::member_mismatched
pub fn session_has_mismatched_member_permit(session: &Document, member: &str) -> bool {
    ADMITTED_SESSION
        .try_with(|scope| member_mismatched(&scope.evidence(session, member)))
        .unwrap_or(false)
}

/// Run a test's attempt under admissions that the test keeps.
#[doc(hidden)]
// formal: no decision — Enter the admission scope of the given members.
pub async fn scope_permits_for_test<T>(
    session_id: Document,
    permits: &[impl SessionPermit],
    attempt: impl Future<Output = T>,
) -> T {
    let permits = permits.iter().map(|permit| permit as &dyn SessionPermit);
    ADMITTED_SESSION
        .scope(AdmittedScope::describe(session_id, permits), attempt)
        .await
}

/// An admitted attempt keeps its slot through session cleanup if its caller
/// is cancelled during a transaction command, including commit and abort.
pub struct AdmittedTransaction {
    session_id: Document,
    guard: KillOnDrop,
}

impl AdmittedTransaction {
    // formal: no decision — Hold one admission.
    pub fn new(permit: impl SessionPermit, session: &GuardedSession) -> Self {
        Self::with_permits(vec![permit], session)
    }

    // formal: no decision — Hold the admission if there is one.
    pub fn with_permit(permit: Option<impl SessionPermit>, session: &GuardedSession) -> Self {
        Self::with_permits(permit.into_iter().collect(), session)
    }

    // formal: no decision — Hold every admission and share cleanup with the session guard.
    pub fn with_permits(permits: Vec<impl SessionPermit>, session: &GuardedSession) -> Self {
        Self {
            session_id: session.id().clone(),
            guard: KillOnDrop {
                admitted: Some(session.admitted.get_or_init(Arc::default).clone()),
                permits: held(permits),
            },
        }
    }

    /// Hold admissions for a session that its test owns separately.
    #[doc(hidden)]
    // formal: no decision — Hold every admission without a session guard.
    pub fn with_permits_for_test(permits: Vec<impl SessionPermit>, session_id: Document) -> Self {
        Self {
            session_id,
            guard: KillOnDrop {
                admitted: None,
                permits: held(permits),
            },
        }
    }

    // formal: no decision — Run the attempt inside its admission scope.
    pub async fn scope<T>(&self, attempt: impl Future<Output = T>) -> T {
        let scope = AdmittedScope::from_permits(self.session_id.clone(), &self.guard.permits);
        ADMITTED_SESSION.scope(scope, attempt).await
    }

    // formal: no decision — Release the admissions without ending the session.
    pub fn disarm(self) {
        self.guard.disarm();
    }

    // formal: no decision — Transfer the scope and admissions to one quarantine owner.
    pub(super) fn into_scope_and_permits(mut self) -> (AdmittedScope, Vec<HeldPermit>) {
        let scope = AdmittedScope::from_permits(self.session_id.clone(), &self.guard.permits);
        self.guard.admitted = None;
        let permits = std::mem::take(&mut self.guard.permits);
        (scope, permits)
    }
}

#[inline(never)]
// formal: no decision — Build the future on the heap.
pub fn box_future<F: Future>(make: impl FnOnce() -> F) -> std::pin::Pin<Box<F>> {
    Box::pin(make())
}

#[inline(never)]
// formal: no decision — Release the admission after any result.
pub fn with_member_permit<T>(
    admission: Option<AdmittedTransaction>,
    attempt: impl Future<Output = T>,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(attempt), |_| true)
}

#[inline(never)]
// formal: no decision — Release the admission after any result of the built attempt.
pub fn run_admitted<T, F: Future<Output = T>>(
    admission: Option<AdmittedTransaction>,
    make: impl FnOnce() -> F,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(make()), |_| true)
}

#[inline(never)]
// formal: no decision — Forward the caller's settlement test.
pub fn with_member_permit_until_settled<T>(
    admission: Option<AdmittedTransaction>,
    attempt: impl Future<Output = T>,
    settled: impl FnOnce(&T) -> bool,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(attempt), settled)
}

#[inline(never)]
// formal: no decision — Forward the caller's settlement test for the built attempt.
pub fn run_admitted_until_settled<T, F: Future<Output = T>>(
    admission: Option<AdmittedTransaction>,
    make: impl FnOnce() -> F,
    settled: impl FnOnce(&T) -> bool,
) -> impl Future<Output = T> {
    run_admitted_boxed(admission, Box::pin(make()), settled)
}

// formal: no decision — Release the admission exactly when the caller calls its result settled.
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
// formal: no decision — Join every cleanup recorded while the operation ran.
pub async fn join_cleanup<T>(operation: impl Future<Output = T>) -> T {
    let cleanups = Arc::new(Mutex::new(Vec::new()));
    let result = TERMINAL_CLEANUP.scope(cleanups.clone(), operation).await;
    let tasks = std::mem::take(&mut *cleanups.lock().expect("terminal cleanup lock"));
    for task in tasks {
        task.await.expect("terminal cleanup task joined");
    }
    result
}

/// Record a cleanup task for a caller that joins its cleanups.
#[doc(hidden)]
// formal: no decision — Append the task when a joining caller exists.
pub fn track_cleanup(cleanup: JoinHandle<()>) {
    let _ = TERMINAL_CLEANUP.try_with(|tasks| {
        tasks.lock().expect("terminal cleanup lock").push(cleanup);
    });
}

/// Guarded terminal commands for every store transaction.
pub trait GuardedTerminal {
    /// `abort_transaction`, ending the server session if cancelled mid-send.
    fn abort_guarded(&mut self) -> impl std::future::Future<Output = Result<()>> + Send;
    /// `commit_transaction`, ending the server session if cancelled mid-send.
    fn commit_guarded(&mut self) -> impl std::future::Future<Output = Result<()>> + Send;
}

#[allow(clippy::disallowed_methods)]
impl GuardedTerminal for ClientSession {
    // formal: no decision — Send the abort under the terminal guard and return its result.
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

    // formal: no decision — Send the commit under the terminal guard and return its result.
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
// formal: blocked — Accept only an unqualified success reply. | MongoDB driver | Decided by cma_kit_mongo::transactions::rules::abort_acknowledged. | transaction_terminal::only_an_acknowledged_kill_keeps_the_client_epoch
pub async fn kill_session(client: &Client, lsid: &Document) -> Result<()> {
    let reply = client
        .database("admin")
        .run_command(doc! { "killSessions": [lsid.clone()] })
        .await?;
    if acknowledged_abort_reply(&reply) {
        return Ok(());
    }
    Err(Error::custom("killSessions acknowledgment is uncertain"))
}

struct KillOnDrop {
    admitted: Option<Arc<AdmittedCleanup>>,
    permits: Vec<HeldPermit>,
}

/// The future using the session and the admission guard may be dropped in
/// either order. Only the last owner can release the session or its permits.
#[derive(Default)]
struct AdmittedCleanup {
    session: OnceLock<Box<ClientSession>>,
    permits: OnceLock<Vec<HeldPermit>>,
}

impl Drop for AdmittedCleanup {
    // formal: core — End the session once both its owners have released it. | OnceLock | The last shared owner drops the cleanup. | transaction_terminal::terminal_rules::admission_cleanup
    fn drop(&mut self) {
        if let Some((session, permits)) =
            admission_cleanup(self.session.take(), self.permits.take())
        {
            spawn_session_kill(session, permits);
        }
    }
}

/// An outer guard for the first server operation, before the driver can
/// guarantee that dropping the session also aborts the transaction.
pub struct GuardedSession {
    session: Option<Box<ClientSession>>,
    armed: Option<Document>,
    admitted: OnceLock<Arc<AdmittedCleanup>>,
}

impl GuardedSession {
    // formal: core — Arm the guard only when requested and not covered by an outer owner. | tokio task local | Coverage comes from the caller's admission and quarantine scopes. | transaction_terminal::terminal_rules::guard_arming
    pub fn new(session: ClientSession, arm: bool) -> Self {
        Self {
            armed: guard_arming(arm, KillOnDrop::covered(&session)).then(|| session.id().clone()),
            session: Some(Box::new(session)),
            admitted: OnceLock::new(),
        }
    }

    // formal: no decision — Return the session to its caller.
    pub fn disarm(mut self) -> ClientSession {
        *self.session.take().expect("guard owns session")
    }
}

impl AdmittedSession for GuardedSession {
    type Held = AdmittedTransaction;

    // formal: no decision — Hold every permit and share cleanup with this session.
    fn hold(permits: Vec<MemberPermit>, session: &Self) -> AdmittedTransaction {
        AdmittedTransaction::with_permits(permits, session)
    }
}

impl From<ClientSession> for GuardedSession {
    // formal: no decision — Own the session without arming the guard.
    fn from(session: ClientSession) -> Self {
        Self::new(session, false)
    }
}

// MongoDB action builders accept impl Into<&mut ClientSession>.
impl<'a> From<&'a mut GuardedSession> for &'a mut ClientSession {
    // formal: no decision — Borrow the owned session.
    fn from(session: &'a mut GuardedSession) -> Self {
        session
    }
}

impl std::ops::Deref for GuardedSession {
    type Target = ClientSession;
    // formal: no decision — Borrow the owned session.
    fn deref(&self) -> &Self::Target {
        self.session.as_deref().expect("guard owns session")
    }
}

impl std::ops::DerefMut for GuardedSession {
    // formal: no decision — Borrow the owned session.
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.session.as_deref_mut().expect("guard owns session")
    }
}

impl Drop for GuardedSession {
    // formal: core — Hand the session to its admission, else end the armed session itself. | MongoDB driver | A cancelled nested terminal command already owns the original. | transaction_terminal::terminal_rules::guard_release
    fn drop(&mut self) {
        let Some(retained) = self.session.take() else {
            return;
        };
        let admitted = self.admitted.take();
        let armed = self.armed.take().map(|lsid| *retained.id() == lsid);
        match (guard_release(admitted.is_some(), armed), admitted) {
            (SessionRelease::HandToAdmission, Some(admitted)) => {
                let _ = admitted.session.set(retained);
            }
            (SessionRelease::EndServerSession, _) => spawn_session_kill(retained, Vec::new()),
            (SessionRelease::HandToAdmission, None) | (SessionRelease::ReturnToPool, _) => {}
        }
    }
}

/// On cancellation retain the actual session, not just its server identity.
/// Checking out the replacement is local to the driver and sends no command.
pub struct TerminalSession<'a> {
    pub session: &'a mut ClientSession,
    spare: Option<Box<ClientSession>>,
}

impl<'a> TerminalSession<'a> {
    // formal: core — Check out a replacement unless an outer owner covers the session. | MongoDB driver | Checkout is local to the driver. | transaction_terminal::terminal_rules::cleanup_covered
    pub async fn borrow(session: &'a mut ClientSession) -> Result<Self> {
        let spare = if KillOnDrop::covered(session) {
            None
        } else {
            Some(Box::new(session.client().start_session().await?))
        };
        Ok(Self { session, spare })
    }

    // formal: no decision — Borrow the replacement that a dropped command would check in.
    pub fn spare(&self) -> &Option<Box<ClientSession>> {
        &self.spare
    }

    // formal: no decision — Keep the original session after its command completed.
    pub fn disarm(mut self) {
        self.spare = None;
    }
}

impl Drop for TerminalSession<'_> {
    // formal: no decision — End the original session when its command was dropped.
    fn drop(&mut self) {
        if let Some(mut retained) = self.spare.take() {
            std::mem::swap(self.session, retained.as_mut());
            spawn_session_kill(retained, Vec::new());
        }
    }
}

impl KillOnDrop {
    // formal: core — The admission or the quarantine owner covers its own session. | tokio task local | Each scope names one driver session. | transaction_terminal::terminal_rules::cleanup_covered
    fn covered(session: &ClientSession) -> bool {
        // The whole-attempt guard or an owning quarantine scope already owns
        // cancellation for this session.
        let admitted = ADMITTED_SESSION
            .try_with(|scope| scope.session_id == *session.id())
            .unwrap_or(false);
        cleanup_covered(admitted, quarantine::session_is_quarantined(session.id()))
    }

    // formal: no decision — Release the shared cleanup without handing it the admissions.
    fn disarm(mut self) {
        self.admitted = None;
    }
}

impl Drop for KillOnDrop {
    // formal: no decision — Hand the admissions to the cleanup shared with the session.
    fn drop(&mut self) {
        if let Some(admitted) = self.admitted.take() {
            let _ = admitted.permits.set(std::mem::take(&mut self.permits));
        }
    }
}

// formal: no decision — Hold the session and admissions until one bounded kill attempt ends.
fn spawn_session_kill(retained: Box<ClientSession>, permits: Vec<HeldPermit>) {
    let client = retained.client();
    let lsid = retained.id().clone();
    let permit_id = first_permit_id(&permits);
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!("cancelled transaction terminal command has no runtime to end its session");
        return;
    };
    let pause = PAUSE_CLEANUP.try_with(Arc::clone).ok();
    let cleanup = runtime.spawn(
        async move {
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
