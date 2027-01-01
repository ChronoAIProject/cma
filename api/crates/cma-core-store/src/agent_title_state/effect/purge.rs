//! A terminal purge may erase custody only while permanent creation identity remains.

use super::purge_rules::{
    title_purge_deadline, title_purge_elapsed, title_purge_identity, title_purge_route,
    TitlePurgeCustody, TitlePurgeIdentity, TitlePurgeRoute,
};
use super::read;
use crate::{agent_log_segments::TransactionLogError, CoreStore};
use layer2_core::sandbox::{store::SandboxStoreError, AgentTitle, AgentTitleEffectState, Sandbox};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use sha2::{Digest, Sha256};
use std::future::Future;

/// The two observations a purge needs beside the Agent rows.
pub trait TitlePurgePort: Sync {
    /// Read the time of the primary in milliseconds.
    fn server_time_ms(&self) -> impl Future<Output = Result<i64, TransactionLogError>> + Send;

    /// Refuse unless the permanent creation row of the Agent remains.
    fn require_provenance(
        &self,
        agent: &str,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), TransactionLogError>> + Send;
}

/// Reads both observations from MongoDB.
pub struct TitlePurgeSource<'a> {
    pub store: &'a CoreStore,
    pub provenance: &'a Collection<Document>,
    /// The application's reader of one creation row.
    pub read_provenance: fn(&Document) -> Result<(), SandboxStoreError>,
}

impl TitlePurgePort for TitlePurgeSource<'_> {
    // formal: blocked — Ask the primary for its time and keep a driver error. | Awaited MongoDB driver | Only an early return follows; the reply is read by server_time and compared by purge_rules::title_purge_elapsed. | store::sandbox_mongo_integration_tests::agent_title_tests::custody::retention::title_custody_purge_accepts_an_unresolved_effect_after_its_claim_deadline
    async fn server_time_ms(&self) -> Result<i64, TransactionLogError> {
        let agents = self.store.agents();
        let reply = agents
            .client()
            .database(&agents.namespace().db)
            .run_command(doc! {"hello": 1})
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(server_time(&reply)?)
    }

    // formal: core — Read the creation row in the purge's transaction and keep the reader's error. | agent_title_state::effect::purge_rules::title_purge_identity
    async fn require_provenance(
        &self,
        agent: &str,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let row = self
            .provenance
            .find_one(doc! {"_id": agent})
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        // Production admission inserts this same permanent unique key; the
        // low-level creation port also refuses its reuse. Neither purge nor
        // any title/fallback/rollback writer deletes creation provenance.
        match title_purge_identity(row.as_ref().map(self.read_provenance)) {
            TitlePurgeIdentity::Kept => Ok(()),
            TitlePurgeIdentity::Missing => Err(SandboxStoreError::Conflict.into()),
            TitlePurgeIdentity::Unreadable(error) => Err(error.into()),
        }
    }
}

/// Read the time of the primary from its reply.
// formal: blocked — Read the time of the primary and refuse a reply without one. | BSON document | The verifier does not see the reply; the test gives a time, another type and no time. | title_purge::only_a_stored_time_is_the_time_of_the_primary
pub fn server_time(reply: &Document) -> Result<i64, SandboxStoreError> {
    Ok(reply
        .get_datetime("localTime")
        .map_err(|_| SandboxStoreError::Conflict)?
        .timestamp_millis())
}

/// Name what an Agent row retains about its title request.
// formal: blocked — Name the custody of each title effect with its own result and deadline. | Layer 2 title effect | The verifier does not see the state; purge_rules::title_purge_route decides what a missing result means, and the test names every state. | title_purge::every_effect_state_names_its_custody
pub fn purge_custody(effect: &AgentTitleEffectState) -> TitlePurgeCustody<&AgentTitle> {
    match effect {
        AgentTitleEffectState::Legacy => TitlePurgeCustody::Legacy,
        AgentTitleEffectState::Ready => TitlePurgeCustody::Ready,
        AgentTitleEffectState::LegacyUnknown => TitlePurgeCustody::LegacyUnknown,
        AgentTitleEffectState::Retained(effect) => TitlePurgeCustody::Retained {
            result: effect.result.as_ref(),
            expires: effect.intent.expires_ms,
        },
    }
}

/// Refuse a purge while a title request may still be answered.
///
/// An unresolved effect is final once nothing can still accept its result
/// (#3275). Acceptance is fenced on server time before the claim deadline
/// that the retained intent records; a legacy attempt retains no capability.
/// Nothing resolves an unresolved effect, so without this a Sandbox whose
/// title request failed could never be purged. No redispatch is possible:
/// permanent creation provenance still prevents the identity's reuse.
// formal: core — Check every row in order, read the time at most once, and require the permanent identity before custody is erased. | agent_title_state::effect::purge_rules::title_purge_route
pub async fn require_finality(
    rows: &[Document],
    sandbox: Option<&Sandbox>,
    session: &mut ClientSession,
    port: &impl TitlePurgePort,
) -> Result<(), TransactionLogError> {
    let mut server_now = None;
    for row in rows {
        let effect = read(row).map_err(|_| SandboxStoreError::Conflict)?;
        let route = title_purge_route(purge_custody(&effect));
        if route == TitlePurgeRoute::Skip {
            continue;
        }
        let id = row
            .get_str("_id")
            .map_err(|_| SandboxStoreError::Conflict)?;
        if let TitlePurgeRoute::CheckDeadline(expires) = route {
            let deadline = title_purge_deadline(expires).ok_or(SandboxStoreError::Conflict)?;
            let now = match server_now {
                Some(now) => now,
                None => {
                    let now = port.server_time_ms().await?;
                    server_now = Some(now);
                    now
                }
            };
            if !title_purge_elapsed(now, deadline) {
                warn_pending(id, sandbox);
                return Err(SandboxStoreError::Conflict.into());
            }
        }
        port.require_provenance(id, session).await?;
    }
    Ok(())
}

// formal: blocked — Log the digests of the Agent, its Sandbox and its lease. | tracing and SHA-256 | The log macro asks whether the level is enabled; the refusal is already decided by purge_rules::title_purge_elapsed. | store::sandbox_mongo_integration_tests::agent_title_tests::custody::retention::title_custody_purge_accepts_an_unresolved_effect_after_its_claim_deadline
fn warn_pending(id: &str, sandbox: Option<&Sandbox>) {
    let sandbox_sha256 =
        sandbox.map(|sandbox| format!("{:x}", Sha256::digest(sandbox.id.as_str().as_bytes())));
    let lease_sha256 = sandbox
        .and_then(|sandbox| sandbox.work.lease.as_ref())
        .map(|lease| {
            let identity = format!("{}:{}", lease.fence, lease.holder);
            format!("{:x}", Sha256::digest(identity.as_bytes()))
        });
    tracing::warn!(
        agent_sha256 = %format_args!("{:x}", Sha256::digest(id.as_bytes())),
        sandbox_sha256 = sandbox_sha256.as_deref().unwrap_or_default(),
        lease_sha256 = lease_sha256.as_deref().unwrap_or_default(),
        "sandbox purge deferred: automatic title provider effect is within its claim deadline"
    );
}
