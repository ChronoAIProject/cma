//! What the ownership store needs from the program that owns its driver sessions.

use crate::agent_ownership::{
    acquisition_ops::AcquisitionCasOutcome,
    member_admission::{AdmittedSession, MemberWriteError},
    membership_lifecycle::LifecycleCollections,
    Member, Membership, OwnershipError, OwnershipToken,
};
use cma_kit_mongo::transactions::CommitResolution;
use cma_types::SandboxId;
use mongodb::{
    bson::{Bson, Document},
    error::{Error, Result},
    options::ClientOptions,
    ClientSession, Collection, Database, IndexModel,
};
use std::{
    fs::OpenOptions,
    future::{Future, IntoFuture},
};

/// The row that no longer admits an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceRefusal {
    ManagerMember,
    AgentOwner,
}

/// One write to a member row, as its diagnostic record names it.
pub struct MemberWrite<'a> {
    pub operation: &'static str,
    pub member: &'a str,
    pub prior_member: Option<&'a str>,
    pub owner: Option<&'a OwnershipToken>,
}

/// The guarded driver session and the program services around the ownership store.
pub trait OwnershipSession:
    AdmittedSession + std::ops::DerefMut<Target = ClientSession> + Sync + 'static
{
    type StoreError: MemberWriteError + Send;
    type WriteTrace: Send;

    const TABLES: LifecycleCollections<'static>;

    /// Run one attempt under the permits that its session holds. The guard ends
    /// the session unless the attempt returned a settled result.
    fn run<T: Send>(
        held: Option<Self::Held>,
        attempt: impl Future<Output = T> + Send,
        settled: impl FnOnce(&T) -> bool + Send,
    ) -> impl Future<Output = T> + Send;

    /// Start a snapshot transaction and fence the current published work.
    fn start(session: &mut ClientSession) -> impl Future<Output = Result<()>> + Send;

    /// Start a snapshot transaction whose first command is the caller's own read.
    fn start_with_read(session: &mut ClientSession) -> impl Future<Output = Result<()>> + Send;

    fn commit(session: &mut ClientSession) -> impl Future<Output = CommitResolution<Error>> + Send;

    fn abort(session: &mut ClientSession) -> impl Future<Output = Result<()>> + Send;

    /// Whether the running attempt holds this member's permit for this session.
    fn is_admitted_for(session: &Document, member: &str) -> bool;

    fn trace_write(write: MemberWrite<'_>, session: &Document) -> Self::WriteTrace;

    fn observe_write<T: Send>(
        trace: Self::WriteTrace,
        write: impl IntoFuture<Output = Result<T>, IntoFuture: Send> + Send,
        matched: impl FnOnce(&T) -> u64 + Send,
    ) -> impl Future<Output = Result<T>> + Send;

    /// The program's explicit switch for persisted receiver diagnostics.
    fn receiver_diagnostics_enabled() -> std::result::Result<bool, OwnershipError>;

    fn require_version(row: &Document) -> std::result::Result<(), String>;

    fn preferred_member<'a>(
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> std::result::Result<Option<&'a Member>, OwnershipError>;

    fn ensure_collections(
        database: &Database,
        names: &[&str],
    ) -> impl Future<Output = std::result::Result<(), String>> + Send;

    fn ensure_index(
        collection: &Collection<Document>,
        index: IndexModel,
    ) -> impl Future<Output = Result<()>> + Send;

    /// Refuse to follow a symbolic link when the process opens its incarnation lock.
    fn configure_incarnation_lock(options: &mut OpenOptions);

    fn observe_heartbeat_pool(options: &mut ClientOptions);

    fn observe_startup_error(error: &Error);

    fn hold_corrupt_row(collection: &str, id: Option<&Bson>);

    fn record_acquisition(outcome: AcquisitionCasOutcome);

    fn record_fence_refusal(refusal: FenceRefusal);
}
