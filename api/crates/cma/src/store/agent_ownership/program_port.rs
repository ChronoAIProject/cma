//! The program services behind the Runner's ownership store.

use super::*;
use crate::binding_diagnostics::{MemberPage, MembershipSource};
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
    member_admission::{AdmittedSession, MemberPermit},
    membership_lifecycle::LifecycleCollections,
    store::{
        member_view::{check_member_pair, observe_member_page, observed_owners, Unobserved},
        work_discovery::{scan_agent_connection_page, scan_owned_agent_work},
        FenceRefusal, MemberWrite, OwnershipSession,
    },
};
use cma_operation_runner::discovery::{connection_page_read, ConnectionPageRead};
use layer2_core::binding_diagnostics::{
    BindingDiagnosticsError, MAX_HOLDS_PER_REPORTER, MAX_REPORTERS,
};
use layer2_core::sandbox::{
    agent_io::InterruptBindReject,
    store::{
        AgentConnectionRecoveryCandidate, AgentWorkDiscovery, Page, PageRequest, MAX_PAGE_SIZE,
    },
};
use layer2_core::SubjectId;
use mongodb::{
    bson::Bson,
    error::{Error, Result as MongoResult},
    options::ClientOptions,
    Database, IndexModel,
};
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    future::{Future, IntoFuture},
};

/// The holds that every reporter together may name.
pub(super) const MAX_HOLDS: usize = MAX_REPORTERS * MAX_HOLDS_PER_REPORTER;

#[async_trait::async_trait]
impl MembershipSource for MongoSandboxStore {
    // formal: no decision — Supply the configured member store and preserve the result of the read.
    async fn list(&self) -> Result<MemberPage, BindingDiagnosticsError> {
        let page = observe_member_page(self.agent_ownership.as_deref(), MAX_REPORTERS)
            .await
            .map_err(unavailable_view)?;
        Ok(MemberPage {
            members: page.members,
            truncated: page.truncated,
        })
    }

    // formal: no decision — Forward the original member pair to Runner check_member_pair and map the unavailable result.
    async fn check(&self, sender: &str, recipient: &str) -> Result<(), BindingDiagnosticsError> {
        check_member_pair(self.agent_ownership.as_deref(), sender, recipient)
            .await
            .map_err(unavailable_view)
    }

    // formal: no decision — Lend the Sandboxes, exact IDs, maximum and schema reader to Runner observed_owners.
    async fn current_owners(
        &self,
        ids: &[SandboxId],
    ) -> Result<BTreeMap<SandboxId, SubjectId>, BindingDiagnosticsError> {
        observed_owners(
            &self.sandboxes,
            ids,
            MAX_HOLDS,
            super::super::work_schema::require,
        )
        .await
        .map_err(unavailable_view)
    }
}

impl MongoSandboxStore {
    // formal: blocked — Use the Runner connection_page_read result with the original BSON filter, cache and telemetry. | store::sandbox_mongo_integration_tests::agent_worker_tests::live_connection_scan_and_recovery_cas_are_complete_and_idempotent
    pub(in crate::store) async fn discover_agent_connections(
        &self,
        page: &PageRequest,
        buckets: Option<&[u16]>,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        let (buckets, limit) = match connection_page_read(page.limit, MAX_PAGE_SIZE, buckets) {
            ConnectionPageRead::Invalid => return Err(SandboxStoreError::InvalidPage),
            ConnectionPageRead::Empty => {
                return Ok(Page {
                    items: Vec::new(),
                    next: None,
                });
            }
            ConnectionPageRead::Read { buckets, limit } => (buckets, limit),
        };
        let mut filter = doc! {
            "document_schema_version": { "$in": [1_i64, 2_i64] },
            "status": { "$in": crate::store::agents::LIVE_STATUSES },
            "record.conversation.conversation_id": { "$type": "string", "$ne": "" },
            "record.conversation.runtime_generation": { "$gt": 0_i64 },
        };
        if let Some(cursor) = page.cursor.as_ref() {
            filter.insert("_id", doc! { "$gt": cursor });
        }
        if let Some(buckets) = buckets {
            filter.insert(
                "shard_id",
                doc! {"$in": buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
            );
        }
        let mut read = crate::store::mongo_read_telemetry::Read::find(self.agents.name());
        // A shard page is a partial observation and cannot complete a fleet cache pass.
        let mut pass = if buckets.is_none() {
            self.agent_connection_observations
                .as_ref()
                .map(|cache| cache.pass())
        } else {
            None
        };
        let (items, next) = scan_agent_connection_page(
            &self.agents,
            filter,
            limit,
            |cursor| {
                read.document(cursor.current().as_bytes().len());
                let validate = || {
                    let document = cursor
                        .deserialize_current()
                        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                    let agent = crate::store::agents::read_agent(&document)?;
                    AgentConnectionRecoveryCandidate::from_agent(&agent).ok_or_else(|| {
                        SandboxStoreError::Corrupt(
                            "agent connection query returned an invalid candidate".into(),
                        )
                    })
                };
                match &self.agent_connection_observations {
                    Some(cache) => cache.resolve(cursor.current(), validate),
                    None => validate(),
                }
            },
            |last| last.agent_id.to_string(),
        )
        .await?;
        read.complete();
        if let Some(pass) = pass.as_mut() {
            pass.complete = true;
        }
        Ok(Page { items, next })
    }

    // formal: blocked — Read the store and member, keep the empty scope result and supply the scoped pipeline to Runner scan_owned_agent_work. | store::agent_failure_pacing::discovery_scope_tests::pipeline_hints_and_owned_candidate_projection_match_active_arms
    pub(in crate::store) async fn due_owned_agent_work(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        let ownership = self
            .agent_ownership
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let instance = self
            .agent_manager_instance
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let discovery_id = crate::sandbox::discovery_batch_id();
        let scope =
            super::super::agent_failure_pacing::discovery::probe_scope(self, now, true).await?;
        if scope.is_empty() {
            tracing::debug!(target: "agent_scheduler_failure", parent: None,
                discovery_id = discovery_id.map(tracing::field::display),
                scanned = 0, foreign_owner = 0, active_claim = 0, assigned_elsewhere = 0,
                candidates = 0, "Agent discovery ownership filter completed"
            );
            return Ok(Vec::new());
        }
        scan_owned_agent_work(
            ownership,
            &self.agents,
            instance,
            now,
            limit,
            discovery_id,
            |last, projection| {
                super::super::agent_failure_pacing::discovery::filtered_owned_candidates_pipeline_scoped(
                    self, now, 100, last, filter, scope, projection,
                )
            },
            || super::super::agent_failure_pacing::discovery::pipeline_hint(scope),
        )
        .await
    }
}

// formal: no decision — Return the application port's fixed unavailability error.
fn unavailable_view(_: Unobserved) -> BindingDiagnosticsError {
    BindingDiagnosticsError::Unavailable
}

/// The guarded session together with the application's own ownership services.
/// Session and trait both come from other crates, so the application needs its own type.
pub(crate) struct OwnershipStoreSession(GuardedSession);

impl From<ClientSession> for OwnershipStoreSession {
    // formal: no decision — Give the session to the shared guard.
    fn from(session: ClientSession) -> Self {
        Self(GuardedSession::from(session))
    }
}

impl std::ops::Deref for OwnershipStoreSession {
    type Target = ClientSession;
    // formal: no decision — Borrow the guarded session.
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for OwnershipStoreSession {
    // formal: no decision — Borrow the guarded session.
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl AdmittedSession for OwnershipStoreSession {
    type Held = AdmittedTransaction;

    // formal: no decision — Hold every permit and share cleanup with the guarded session.
    fn hold(permits: Vec<MemberPermit>, session: &Self) -> AdmittedTransaction {
        AdmittedTransaction::with_permits(permits, &session.0)
    }
}

impl OwnershipSession for OwnershipStoreSession {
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
        record_cas(CasWorker::Ownership, acquisition_metric(outcome));
    }

    fn record_fence_refusal(refusal: FenceRefusal) {
        match refusal {
            FenceRefusal::ManagerMember => InterruptBindReject::ManagerMember,
            FenceRefusal::AgentOwner => InterruptBindReject::AgentOwner,
        }
        .record();
    }
}

// formal: no decision — Name the same acquisition outcome in the metric of this program.
fn acquisition_metric(outcome: AcquisitionCasOutcome) -> CasOutcome {
    match outcome {
        AcquisitionCasOutcome::Applied => CasOutcome::Applied,
        AcquisitionCasOutcome::StaleFence => CasOutcome::StaleFence,
        AcquisitionCasOutcome::WriteConflict => CasOutcome::WriteConflict,
        AcquisitionCasOutcome::Unknown => CasOutcome::Unknown,
        AcquisitionCasOutcome::Other => CasOutcome::Other,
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
