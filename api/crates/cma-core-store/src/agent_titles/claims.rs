//! Claims on the automatic title of an Agent.

use std::time::SystemTime;

use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, Agent, AgentTitleClaim, AgentTitleClaimRequest,
        AgentTitleStoreError, AgentTitleTranscript, Sandbox, AGENT_TITLE_MAX_ATTEMPTS,
    },
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};

use super::{
    completion::TitleWritePort,
    map_store_error,
    rules::title_source,
    snapshot_session, transcript, unavailable,
    write_errors::{map_domain, map_transaction_log, ApplyError},
    TitleReadPort,
};
use crate::{
    agent_log_segments::{log_store::AgentLogs, ordinary, read_format, read_observation::ReadPort},
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        scan_telemetry::ScanCaller,
    },
    agent_title_state::{
        checked_claim_times, claim_fields,
        effect::{initial_fields, legacy_unknown_fields},
        mutation::rules::Effect,
        read_title_state, record_title_value, TitleState, TITLE,
    },
    worktrees::rules::cas_matched_one,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};

pub mod attempts;
pub mod rules;

use rules::{
    title_admission, title_claim_confirmed, title_claim_end, title_claim_plan,
    title_claim_server_time, title_custody_start, title_filter_coordinate, title_holder_allowed,
    title_lease_hold, title_parent_fence_valid, title_parentage, StoredParentFence, TitleAdmission,
    TitleCustodyStart, TitleLeaseHold, TitleParentFacts, TitleParentage,
};

/// The Agent field that binds a claim to its Sandbox.
pub const CLAIM_LINEAGE: &str = "title_claim_lineage";

/// The result of one attempt to claim a title.
pub enum TitleClaimStep {
    /// Nothing was written: no claim is possible or the request already holds one.
    Settled(Option<AgentTitleClaim>),
    Written(AgentTitleClaim),
}

/// Read the complete turn that a title needs in the transaction of its claim.
// formal: blocked — Ask the certified index first, and scan the whole log of an Agent that has none. | MongoDB driver and Layer 2 Agent log | The index reader answers for every segmented Agent, so only a log without segments is scanned. A damaged log is closed by the scan. | title_claims::a_claim_reads_the_whole_turn_of_its_agent
pub async fn claim_transcript<A: Sync, P: ReadPort>(
    logs: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<Option<AgentTitleTranscript>, ApplyError> {
    let row = logs
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(|| map_domain(SandboxStoreError::NotFound))?;
    let indexed = ordinary::title(logs, agent, &row, session).await;
    if let Some(transcript) = indexed.map_err(map_transaction_log)? {
        return Ok(transcript);
    }
    let mut entries = Vec::new();
    let scan = complete_scan::complete(
        logs,
        ScanCaller::TitleDiscovery,
        &agent.id,
        agent.conversation.last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            entries.push(entry);
            Ok(())
        },
    );
    scan.await.map_err(map_transaction_log)?;
    Ok(AgentTitleTranscript::from_agent_log(agent, &entries))
}

// formal: core — Refuse a holder without a usable name and convert the start and the end of the claim. | Layer 2 claim request and SystemTime | Measure the name and add the request's duration to the start; a time that cannot be added is an invalid claim. | agent_titles::claims::rules::title_holder_allowed
pub fn requested_times(
    request: &AgentTitleClaimRequest,
    now: SystemTime,
) -> Result<(DateTime, DateTime), AgentTitleStoreError> {
    let holder = request.holder();
    if !title_holder_allowed(holder.trim().is_empty(), holder.len()) {
        return Err(AgentTitleStoreError::InvalidClaim);
    }
    let expires_at = now
        .checked_add(request.ttl())
        .ok_or(AgentTitleStoreError::InvalidClaim)?;
    checked_claim_times(now, expires_at)
}

impl CoreStore {
    /// Claim the title of one Agent in the caller's transaction.
    ///
    /// `requested` is the start and the end by the caller's clock. They count
    /// only while no provider effect is retained.
    // formal: core — Decide on the stored title, effect, lease and retry in this order, then write the claim on the unchanged Agent. | MongoDB driver and Layer 2 claim | Every read and the write use the caller's session; a write without exactly one Agent is unavailable. Also decided by title_claim_server_time, title_claim_end, title_lease_hold and title_claim_plan. | agent_titles::claims::rules::title_admission
    pub async fn claim_agent_title<P: TitleWritePort>(
        &self,
        port: &P,
        request: &AgentTitleClaimRequest,
        custody: bool,
        requested: (DateTime, DateTime),
        session: &mut ClientSession,
    ) -> Result<TitleClaimStep, ApplyError> {
        let settled = Ok(TitleClaimStep::Settled(None));
        let Some(row) = self
            .title_row_at_server_time(request.agent_id(), session)
            .await?
        else {
            return settled;
        };
        let (agent, state, server_now) = title_claimant(&row, P::Reads::read_agent)?;
        let effect = Effect::from(&state.effect);
        let (now, expires_at) = if title_claim_server_time(custody, effect) {
            let end = title_claim_end(server_now.timestamp_millis(), request.ttl().as_millis())
                .ok_or(ApplyError::Domain(AgentTitleStoreError::InvalidClaim))?;
            (server_now, DateTime::from_millis(end))
        } else {
            requested
        };
        let stored = state.stored.as_ref().map(|title| title.source.into());
        match title_admission(agent.status, stored, effect) {
            TitleAdmission::Settled => return settled,
            TitleAdmission::ReadTranscript => {
                let transcript = claim_transcript(port.logs(), &agent, session).await?;
                if transcript.is_none() {
                    return settled;
                }
            }
            TitleAdmission::Admitted => {}
        }
        if let Some(lease) = &state.lease {
            let same_request = lease.matches_request(request);
            let expires = lease.expires_at.timestamp_millis();
            match title_lease_hold(expires, same_request, now.timestamp_millis()) {
                TitleLeaseHold::Free => {}
                TitleLeaseHold::SameRequest => {
                    let claim = lease.to_claim(request).with_attempts(state.retry.attempts);
                    return Ok(TitleClaimStep::Settled(Some(claim)));
                }
                TitleLeaseHold::OtherRequest => return settled,
            }
        }
        let Some(plan) = title_claim_plan(
            effect,
            state.retry.eligible(now),
            state.retry.attempts,
            AGENT_TITLE_MAX_ATTEMPTS,
        ) else {
            return settled;
        };
        let Some(parent_row) = self
            .sandboxes()
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return settled;
        };
        let parent = P::read_sandbox(&parent_row).map_err(map_domain)?;
        let Some(lineage) =
            title_lineage(&agent, &parent, &parent_row).map_err(ApplyError::Domain)?
        else {
            return settled;
        };
        let claim = AgentTitleClaim::acquired(
            request.clone(),
            plan.mode.into(),
            now.to_system_time(),
            expires_at.to_system_time(),
        )
        .with_attempts(plan.attempts);
        let (filter, fields) = title_claim_write(&agent, &state, &claim, lineage, custody);
        let result = self
            .agents()
            .update_one(filter, doc! { "$set": fields })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if !cas_matched_one(result.matched_count) {
            return Err(ApplyError::Domain(AgentTitleStoreError::Unavailable));
        }
        Ok(TitleClaimStep::Written(claim))
    }

    // Read the database clock beside the exact Agent in this transaction. A
    // caller clock jump cannot grant, extend or prematurely steal custody.
    // formal: blocked — Read the Agent row and add the time of the database to it. | Awaited MongoDB driver | Only early returns follow; title_claimant reads the row and its added time. | store::sandbox_mongo_integration_tests::agent_title_tests::custody::receipts::title_custody_claims_use_server_time_despite_caller_clock_jumps
    async fn title_row_at_server_time(
        &self,
        id: &AgentId,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, ApplyError> {
        let mut cursor = self
            .agents()
            .aggregate([
                doc! {"$match": {"_id": id.as_str()}},
                doc! {"$set": {SERVER_NOW: "$$NOW"}},
            ])
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let row = cursor
            .stream(session)
            .try_next()
            .await
            .map_err(ApplyError::Driver)?;
        Ok(row)
    }

    /// Whether a claim stands after its commit had an unknown result.
    // formal: core — Read the Agent at the time of the commit and require the exact lease and its transcript. | MongoDB driver and Layer 2 claim | A missing Agent holds no lease; the transcript is read only for a held one. | agent_titles::claims::rules::title_claim_confirmed
    pub async fn agent_title_claim_confirmed<P: TitleReadPort>(
        &self,
        port: &P,
        claim: &AgentTitleClaim,
        snapshot_time: Timestamp,
    ) -> Result<bool, AgentTitleStoreError> {
        let mut session = snapshot_session(port.logs().client, Some(snapshot_time)).await?;
        let row = self
            .agents()
            .find_one(doc! { "_id": claim.agent_id().as_str() })
            .read_concern(ReadConcern::snapshot())
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(title_claim_confirmed(false, None));
        };
        let agent = P::Reads::read_agent(&row).map_err(map_store_error)?;
        let state = read_title_state(&row, &agent)?;
        let held = state
            .lease
            .as_ref()
            .is_some_and(|lease| lease.matches_claim(claim));
        let transcript = if held {
            let source = title_source(read_format(&row).map_err(map_store_error)?.is_some());
            let transcript = transcript(port, &agent, &mut session, source).await?;
            Some(transcript.is_some())
        } else {
            None
        };
        Ok(title_claim_confirmed(held, transcript))
    }
}

const SERVER_NOW: &str = "title_server_now";

/// Decode an Agent row that carries the time of the database.
// formal: blocked — Decode the Agent, its title state and the added time; a row without that time is corrupt. | BSON document and Layer 2 Agent | The verifier does not see the document; the test reads a time, another type and no time. | title_claims::a_claimant_needs_the_time_of_the_database
pub fn title_claimant(
    row: &Document,
    read_agent: impl Fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<(Agent, TitleState, DateTime), ApplyError> {
    let agent = read_agent(row).map_err(map_domain)?;
    let state = read_title_state(row, &agent).map_err(ApplyError::Domain)?;
    let now = row
        .get_datetime(SERVER_NOW)
        .map_err(|_| ApplyError::Domain(AgentTitleStoreError::Corrupt))?;
    Ok((agent, state, *now))
}

/// Give the predicate and the fields of a new claim.
// formal: core — Write the claim on the unchanged Agent and title, start custody when it is due and fence a claim under custody by the database clock. | Layer 2 claim and BSON document | Join the claim fields with its lineage and compare the end of the claim with the time of the database. Also decided by title_claim_server_time. | agent_titles::claims::rules::title_custody_start
pub fn title_claim_write(
    agent: &Agent,
    state: &TitleState,
    claim: &AgentTitleClaim,
    lineage: Document,
    custody: bool,
) -> (Document, Document) {
    let effect = Effect::from(&state.effect);
    let mut filter = current_agent_filter(agent);
    filter.insert(TITLE, record_title_value(agent));
    filter.insert("record.title", record_title_value(agent));
    let mut fields = claim_fields(claim, state.stored.is_some());
    fields.insert(CLAIM_LINEAGE, lineage);
    match title_custody_start(custody, effect, state.attempted) {
        TitleCustodyStart::Unchanged => {}
        // Legacy attempts have no provider finality proof. Upgrading must
        // not reinterpret them as new, safely retryable obligations.
        TitleCustodyStart::Unresolved => fields.extend(legacy_unknown_fields()),
        TitleCustodyStart::Ready => fields.extend(initial_fields()),
    }
    if title_claim_server_time(custody, effect) {
        let expires_at = DateTime::from_system_time(claim.expires_at());
        filter.insert("$expr", doc! {"$lt": ["$$NOW", expires_at]});
    }
    (filter, fields)
}

/// Bind a claim to the active Sandbox of its Agent, or give nothing when it has none.
// formal: core — Bind the claim to the Agent, its active Sandbox, both generations and the operation fence. | Layer 2 Agent, Sandbox and BSON document | Borrow the identities, owners and generations and write the accepted values under fixed names. | agent_titles::claims::rules::title_parentage
pub fn title_lineage(
    agent: &Agent,
    parent: &Sandbox,
    parent_row: &Document,
) -> Result<Option<Document>, AgentTitleStoreError> {
    let parentage = title_parentage(TitleParentFacts {
        agent_status: agent.status,
        agent_sandbox: agent.sandbox_id.as_str(),
        agent_owner: agent.owner.as_str(),
        agent_generation: agent.conversation.runtime_generation,
        parent: parent.id.as_str(),
        parent_owner: parent.owner.as_str(),
        parent_status: parent.status,
        parent_generation: parent
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation),
    });
    match parentage {
        TitleParentage::Refused => Ok(None),
        TitleParentage::Corrupt => Err(AgentTitleStoreError::Corrupt),
        TitleParentage::Bound {
            agent_generation,
            parent_generation,
        } => Ok(Some(doc! {
            "agent_id": agent.id.as_str(),
            "sandbox_id": parent.id.as_str(),
            "owner": agent.owner.as_str(),
            "workspace_id": agent.workspace_id.as_str(),
            "worktree_id": agent.worktree_id.as_str(),
            "conversation_id": agent.conversation.conversation_id.as_deref(),
            "agent_generation": agent_generation,
            "parent_generation": parent_generation,
            "parent_fence": parent_fence(parent_row)?,
        })),
    }
}

// formal: core — Keep the operation fence of a Sandbox with its stored width, or null without an operation. | BSON document | Name the type of the stored fence and copy the accepted value. | agent_titles::claims::rules::title_parent_fence_valid
fn parent_fence(row: &Document) -> Result<Bson, AgentTitleStoreError> {
    let fence = stored_parent_fence(row);
    if !title_parent_fence_valid(fence) {
        return Err(AgentTitleStoreError::Corrupt);
    }
    Ok(match fence {
        StoredParentFence::Int32(fence) => Bson::Int32(fence),
        StoredParentFence::Int64(fence) => Bson::Int64(fence),
        StoredParentFence::NoLease | StoredParentFence::Malformed => Bson::Null,
    })
}

/// Name the operation fence of a Sandbox row by its type.
// formal: blocked — Name the stored operation fence by its type. | BSON value | The verifier does not see the value; the test stores every BSON type as the lease and as its fence. | title_claims::each_stored_fence_is_named_by_its_type
pub fn stored_parent_fence(row: &Document) -> StoredParentFence {
    match row.get("op_lease") {
        None | Some(Bson::Null) => StoredParentFence::NoLease,
        Some(Bson::Document(lease)) => match lease.get("op_fence") {
            Some(Bson::Int32(fence)) => StoredParentFence::Int32(*fence),
            Some(Bson::Int64(fence)) => StoredParentFence::Int64(*fence),
            _ => StoredParentFence::Malformed,
        },
        Some(_) => StoredParentFence::Malformed,
    }
}

/// Match the Sandbox row while the lineage of a claim still holds.
// formal: blocked — Match the active Sandbox with the owner and generation of the lineage, its unchanged revision and its valid fence. | BSON document | The verifier does not see the documents; the test fixes the exact filter and refuses a missing field or a wrong fence as corrupt. | title_claims::a_parent_filter_binds_the_whole_lineage
pub fn title_parent_filter(
    row: &Document,
    lineage: &Document,
) -> Result<Document, AgentTitleStoreError> {
    let revision = row.get("revision").ok_or(AgentTitleStoreError::Corrupt)?;
    Ok(doc! {
        "_id": lineage.get("sandbox_id").ok_or(AgentTitleStoreError::Corrupt)?,
        "owner": lineage.get("owner").ok_or(AgentTitleStoreError::Corrupt)?,
        "status": "active",
        "revision": revision,
        "record.revision": revision,
        "record.runtime.provision_generation":
            lineage.get("parent_generation").ok_or(AgentTitleStoreError::Corrupt)?,
        "op_lease.op_fence": parent_fence(row)?,
        "channel_reuse_cleanup_execution": {"$exists": false},
    })
}

/// Match the Agent row that was read, while no reuse cleanup runs.
// formal: core — Match the Agent with its exact revision and last sequence. | Layer 2 Agent and BSON document | Pass the revision and the sequence and write the accepted schema versions. | agent_titles::claims::rules::title_filter_coordinate
pub fn current_agent_filter(agent: &Agent) -> Document {
    let last_seq = title_filter_coordinate(agent.conversation.last_seq);
    doc! {
        "channel_reuse_cleanup_execution": { "$exists": false },
        "_id": agent.id.as_str(),
        "document_schema_version": { "$in": [DOCUMENT_SCHEMA_VERSION, 2_i64] },
        "revision": title_filter_coordinate(agent.revision),
        "last_seq": last_seq,
        "record.conversation.last_seq": last_seq,
    }
}
