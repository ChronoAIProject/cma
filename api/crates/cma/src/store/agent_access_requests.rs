//! Durable owner consent, original-conversation identity and leased execution.
#[cfg(test)]
use super::sandbox_mongo::is_transient;
use super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::agent_access::{validate_access_services, AgentAccessError};
use layer2_core::sandbox::agent_access_tool::{AgentAccessProposal, AgentAccessRequester};
use layer2_core::sandbox::agent_io::AgentAuthorizationRevision;
use layer2_core::{AgentId, ServiceId, SubjectId};
use mongodb::{bson::doc, ClientSession};

pub(crate) const COLLECTION: &str = "agent_access_requests";
const ACTIVE: [&str; 8] = [
    "pending",
    "connecting",
    "waiting_quiet",
    "updating",
    "pausing",
    "granting",
    "reviving",
    "notifying",
];
const APPLYING: [&str; 6] = [
    "waiting_quiet",
    "updating",
    "pausing",
    "granting",
    "reviving",
    "notifying",
];

pub(in crate::store) enum Error {
    Domain(AgentAccessError),
    Driver(mongodb::error::Error),
    Discovery(mongodb::error::Error),
    DiscoveryStopped,
}
impl From<AgentAccessError> for Error {
    fn from(value: AgentAccessError) -> Self {
        Self::Domain(value)
    }
}
impl From<mongodb::error::Error> for Error {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}
type TxResult<T> = Result<T, Error>;

fn provenance_error(error: super::resource_access::ReadError) -> Error {
    match error {
        super::resource_access::ReadError::Driver(error) => Error::Driver(error),
        _ => Error::Domain(AgentAccessError::NotFound),
    }
}

macro_rules! transaction {
    ($store:expr, $session:ident, $body:block) => {{
        transaction!(
            $store,
            $session,
            |_: &mongodb::error::Error| true,
            None,
            may_have_written,
            $body
        )
    }};
    ($store:expr, $session:ident, $retry:expr, $stop:expr, $has_write:expr, $body:block) => {{
        let store = $store;
        let retry = $retry;
        let has_write = $has_write;
        let stop = $stop;
        let mut outcome = Err(AgentAccessError::Unavailable);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            // A positively known abort at session start or the start fence
            // retries within the budget; any other failure stays unavailable.
            let mut owned_session = match store.client.start_session().await {
                Ok(session) => session,
                Err(error)
                    if crate::store::sandbox_mongo::is_transient(&error) && retry(&error) =>
                {
                    continue;
                }
                Err(_) => break,
            };
            let start = crate::store::contention::finish_discovery(
                stop,
                start_transaction(&mut owned_session),
            );
            let Some(started) = access_transaction_phase(stop, "start", start).await else {
                break;
            };
            if let Err(error) = started {
                if crate::store::sandbox_mongo::is_transient(&error) && retry(&error) {
                    continue;
                }
                break;
            }
            let $session = &mut owned_session;
            let result: TxResult<_> = access_transaction_phase(stop, "body", async { $body }).await;
            let value = match result {
                Ok(value) => value,
                Err(Error::DiscoveryStopped) => break,
                Err(Error::Discovery(error)) => {
                    let abort = access_transaction_phase(
                        stop,
                        "abort_discovery",
                        owned_session.abort_guarded(),
                    );
                    if crate::store::contention::finish_discovery(stop, abort)
                        .await
                        .is_some()
                        && is_confirmed_body_retry(&error)
                        && retry(&error)
                    {
                        continue;
                    }
                    break;
                }
                Err(Error::Driver(error)) => {
                    let _ = access_transaction_phase(stop, "abort", owned_session.abort_guarded())
                        .await;
                    if is_confirmed_body_retry(&error) && retry(&error) {
                        continue;
                    }
                    outcome = Err(AgentAccessError::Unavailable);
                    break;
                }
                Err(Error::Domain(error)) => {
                    let _ = access_transaction_phase(stop, "abort", owned_session.abort_guarded())
                        .await;
                    outcome = Err(error);
                    break;
                }
            };
            let commit =
                access_transaction_phase(stop, "commit", commit_transaction(&mut owned_session));
            let committed = if has_write(&value) {
                commit.await
            } else {
                match crate::store::contention::finish_discovery(stop, commit).await {
                    Some(result) => result,
                    None => break,
                }
            };
            match committed {
                CommitOutcome::Committed => {
                    outcome = Ok(value);
                    break;
                }
                CommitOutcome::Retry(error) if retry(&error) => continue,
                _ => {
                    outcome = Err(AgentAccessError::Unavailable);
                    break;
                }
            }
        }
        outcome
    }};
}

fn may_have_written<T>(_: &T) -> bool {
    true
}

async fn access_transaction_phase<T>(
    stop: Option<&tokio::sync::watch::Receiver<bool>>,
    phase: &'static str,
    work: impl std::future::Future<Output = T>,
) -> T {
    if stop.is_some() {
        crate::store::contention::transaction_phase("agent_access", phase, work).await
    } else {
        work.await
    }
}

mod approval_consent;
mod authority;
mod records;
use authority::valid_owner_authorization;
pub(in crate::store) use records::{document, lease_filter, read};
pub(crate) use records::{
    AgentAccessDecision, AgentAccessHotUpdate, AgentAccessLease, AgentAccessNotificationIntent,
    AgentAccessPhase, AgentAccessProgress, AgentAccessRecord, AgentAccessScopeMode,
    ConnectionApprovalBinding,
};
mod lineage;
pub(in crate::store) mod proxy_approval;
pub(in crate::store) use lineage::validate_lineage_transaction;
pub(crate) use proxy_approval::Approver;
mod admission;
#[cfg(test)]
mod catalog_admission_tests;
pub(crate) use admission::CatalogAdmission;
#[cfg(test)]
mod admission_retry_contract;
mod decisions;
pub(crate) use decisions::{ApprovalCatalog, ApprovalSelection};
pub(in crate::store) mod grant;
mod hot_grant;
mod notification;
mod owner_scope;
mod retry;
#[cfg(test)]
mod retry_tests;
#[cfg(test)]
pub(crate) mod tests;
mod worker;

pub(super) async fn ensure_indexes(
    store: &MongoSandboxStore,
) -> Result<(), layer2_core::StoreError> {
    for keys in [
        doc! {"record.requester.agent_id":1,"record.created_at":-1},
        doc! {"record.requester.agent_id":1,"record.proposal.retry_of":1},
        doc! {"record.requester.sandbox_id":1,"record.phase":1},
        doc! {"record.phase":1,"record.retry_at":1,"record.lease.expires_at":1},
    ] {
        crate::store::schema::startup_indexes(
            &store.agent_access_requests,
            [mongodb::IndexModel::builder().keys(keys).build()],
        )
        .await
        .map_err(|_| {
            layer2_core::StoreError::Unavailable("Agent access request index unavailable".into())
        })?;
    }
    Ok(())
}

pub(in crate::store) fn now_millis() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}
pub(super) fn command_hash(key: &str) -> Result<String, AgentAccessError> {
    if key.is_empty() || key.len() > 128 || key.trim() != key || key.chars().any(char::is_control) {
        return Err(AgentAccessError::Invalid);
    }
    records::digest(&("agent-access-decision-v1", key))
}
async fn fence(
    store: &MongoSandboxStore,
    snapshot: &layer2_core::sandbox::store::AgentProvenanceSnapshot,
    session: &mut ClientSession,
) -> TxResult<()> {
    super::resource_access::fence_lineage(store, &snapshot.resource, session)
        .await
        .map_err(|error| match error {
            super::resource_access::ReadError::Driver(error) => Error::Driver(error),
            _ => Error::Domain(AgentAccessError::Conflict),
        })
}
async fn replace(
    store: &MongoSandboxStore,
    previous_revision: u64,
    record: &AgentAccessRecord,
    session: &mut ClientSession,
) -> TxResult<()> {
    let revision = i64::try_from(previous_revision).map_err(|_| AgentAccessError::Unavailable)?;
    let result = store
        .agent_access_requests
        .replace_one(
            doc! {"_id": &record.id,"record.revision":revision,
            "document_schema_version":DOCUMENT_SCHEMA_VERSION},
            document(record)?,
        )
        .session(session)
        .await?;
    if result.matched_count != 1 {
        return Err(AgentAccessError::Conflict.into());
    }
    Ok(())
}

async fn replace_leased(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    previous_revision: u64,
    record: &AgentAccessRecord,
    session: &mut ClientSession,
) -> TxResult<()> {
    let mut predicate = lease_filter(lease, now_millis());
    predicate.insert(
        "record.revision",
        i64::try_from(previous_revision).map_err(|_| AgentAccessError::Unavailable)?,
    );
    if store
        .agent_access_requests
        .replace_one(predicate, document(record)?)
        .session(session)
        .await?
        .matched_count
        != 1
    {
        return Err(AgentAccessError::Conflict.into());
    }
    Ok(())
}
