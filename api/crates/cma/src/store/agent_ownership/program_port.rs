//! The program services behind the Runner's ownership store.

use super::*;
use crate::store::{
    member_write_diagnostics::MemberWrite as WriteTrace,
    transaction_terminal::{
        session_is_admitted_for, with_member_permit_until_settled, AdmittedTransaction,
        GuardedSession, GuardedTerminal as _,
    },
};
use crate::telemetry::work::lifecycle::{record_cas, CasOutcome, CasWorker};
use cma_operation_runner::agent_ownership::{
    acquisition_ops::AcquisitionCasOutcome,
    failure_record,
    membership_lifecycle::LifecycleCollections,
    store::{FenceRefusal, MemberWrite, OwnershipSession},
};
use layer2_core::sandbox::agent_io::InterruptBindReject;
use mongodb::{
    bson::Bson,
    error::{Error, Result as MongoResult},
    options::ClientOptions,
    Database, IndexModel,
};
use std::{
    fs::OpenOptions,
    future::{Future, IntoFuture},
};

impl OwnershipSession for GuardedSession {
    type StoreError = SandboxStoreError;
    type WriteTrace = WriteTrace;

    const TABLES: LifecycleCollections<'static> = LifecycleCollections {
        sandbox: crate::store::sandbox_mongo::SANDBOXES,
        workspace: crate::store::sandbox_mongo::WORKSPACES,
        agent: crate::store::sandbox_mongo::AGENTS,
        outbox: "outbox_debts",
    };

    fn run<T: Send>(
        held: Option<AdmittedTransaction>,
        attempt: impl Future<Output = T> + Send,
        settled: impl FnOnce(&T) -> bool + Send,
    ) -> impl Future<Output = T> + Send {
        with_member_permit_until_settled(held, attempt, settled)
    }

    async fn start(session: &mut ClientSession) -> MongoResult<()> {
        crate::store::sandbox_mongo::start_transaction(session).await
    }

    async fn start_with_read(session: &mut ClientSession) -> MongoResult<()> {
        crate::store::sandbox_mongo::start_read_first_transaction(session).await
    }

    async fn commit(session: &mut ClientSession) -> crate::store::sandbox_mongo::CommitOutcome {
        crate::store::sandbox_mongo::commit_transaction(session).await
    }

    async fn abort(session: &mut ClientSession) -> MongoResult<()> {
        session.abort_guarded().await
    }

    fn is_admitted_for(session: &Document, member: &str) -> bool {
        session_is_admitted_for(session, member)
    }

    fn trace_write(write: MemberWrite<'_>, session: &Document) -> WriteTrace {
        WriteTrace::start(
            write.operation,
            write.member,
            write.prior_member,
            write.owner,
            Some(session),
        )
    }

    async fn observe_write<T: Send>(
        trace: WriteTrace,
        write: impl IntoFuture<Output = MongoResult<T>, IntoFuture: Send> + Send,
        matched: impl FnOnce(&T) -> u64 + Send,
    ) -> MongoResult<T> {
        trace.observe_match(write, matched).await
    }

    fn receiver_diagnostics_enabled() -> Result<bool, OwnershipError> {
        failure_record::diagnostics_enabled(std::env::var(
            "CHRONO_AGENT_MANAGER_OWNERSHIP_DIAGNOSTICS_ENABLED",
        ))
    }

    fn require_version(row: &Document) -> Result<(), String> {
        crate::store::sandbox_mongo::require_version(row)
    }

    fn preferred_member<'a>(
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        crate::agent_manager::shard_router::preferred_member(parent, membership)
    }

    async fn ensure_collections(database: &Database, names: &[&str]) -> Result<(), String> {
        crate::store::schema::ensure_collections(database, names)
            .await
            .map_err(|error| error.to_string())
    }

    async fn ensure_index(collection: &Collection<Document>, index: IndexModel) -> MongoResult<()> {
        crate::store::schema::startup_indexes(collection, [index]).await
    }

    fn configure_incarnation_lock(options: &mut OpenOptions) {
        configure_incarnation_lock_open(options);
    }

    fn observe_heartbeat_pool(options: &mut ClientOptions) {
        crate::store::mongo_latency::observe_pool(options, "heartbeat", "heartbeat");
    }

    fn observe_startup_error(error: &Error) {
        crate::startup::observe_mongo_startup_error(error);
    }

    fn hold_corrupt_row(collection: &str, id: Option<&Bson>) {
        crate::store::schema::log_held_document(collection, id);
    }

    fn record_acquisition(outcome: AcquisitionCasOutcome) {
        record_cas(
            CasWorker::Ownership,
            match outcome {
                AcquisitionCasOutcome::Applied => CasOutcome::Applied,
                AcquisitionCasOutcome::StaleFence => CasOutcome::StaleFence,
                AcquisitionCasOutcome::WriteConflict => CasOutcome::WriteConflict,
                AcquisitionCasOutcome::Unknown => CasOutcome::Unknown,
                AcquisitionCasOutcome::Other => CasOutcome::Other,
            },
        );
    }

    fn record_fence_refusal(refusal: FenceRefusal) {
        match refusal {
            FenceRefusal::ManagerMember => InterruptBindReject::ManagerMember,
            FenceRefusal::AgentOwner => InterruptBindReject::AgentOwner,
        }
        .record();
    }
}

// formal: no decision — Apply the kernel's no-follow flag on Unix to the exact lock options.
fn configure_incarnation_lock_open(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    let _ = options;
}

#[cfg(all(test, unix))]
#[test]
fn incarnation_lock_open_refuses_a_symlink() {
    let directory =
        std::env::temp_dir().join(format!("cma-incarnation-open-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&directory).unwrap();
    let target = directory.join("existing");
    let lock = directory.join("lock");
    std::fs::write(&target, b"existing lock bytes").unwrap();
    std::os::unix::fs::symlink(&target, &lock).unwrap();
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    configure_incarnation_lock_open(&mut options);
    let error = options.open(&lock).unwrap_err();
    let existing = std::fs::read(&target).unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert_eq!(error.raw_os_error(), Some(libc::ELOOP));
    assert_eq!(existing, b"existing lock bytes");
}
