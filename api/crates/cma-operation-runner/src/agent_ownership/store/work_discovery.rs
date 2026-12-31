//! Scan past peers' work while keeping local work and recoverable claims discoverable.

use super::{effects, records, MongoAgentOwnership, OwnershipSession};
use crate::agent_ownership::effect_owner_rules::{
    discovered_candidate, discovery_live_owner, owned_work, unowned_work, DiscoveredWork,
};
use crate::agent_ownership::member_admission::MemberWriteError;
use crate::agent_ownership::member_view_rules::page_is_full;
use crate::agent_ownership::{OwnershipStore, ParentPlacement};
use crate::discovery::{
    connection_page_has_more, connection_page_query_limit, ConnectionPageLimit,
};
use cma_types::{AgentId, SandboxId};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::Hint,
    Collection, Cursor,
};
use std::collections::BTreeMap;
use uuid::Uuid;

// formal: core — Read and decode the original Mongo page, then remove the lookahead row and carry the last retained key exactly when indicated. | discovery::connection_page_has_more
pub async fn scan_agent_connection_page<Row, StoreError: MemberWriteError>(
    agents: &Collection<Document>,
    filter: Document,
    limit: ConnectionPageLimit,
    mut decode: impl FnMut(&Cursor<Document>) -> Result<Row, StoreError>,
    candidate_key: impl FnOnce(&Row) -> String,
) -> Result<(Vec<Row>, Option<String>), StoreError> {
    let mut cursor = agents
        .find(filter)
        .sort(doc! { "_id": 1 })
        .limit(connection_page_query_limit(&limit))
        .await
        .map_err(failure)?;
    let mut items = Vec::new();
    while cursor.advance().await.map_err(failure)? {
        items.push(decode(&cursor)?);
    }
    let next = if connection_page_has_more(items.len(), &limit) {
        items.pop();
        Some(candidate_key(
            items
                .last()
                .expect("a bounded connection page has a last item"),
        ))
    } else {
        None
    };
    Ok((items, next))
}

// formal: core — Scan the original Mongo queries, taking only the exact candidate authorized by the live-owner or placement rules. | agent_ownership::effect_owner_rules::discovered_candidate
pub async fn scan_owned_agent_work<S: OwnershipSession>(
    ownership: &MongoAgentOwnership<S>,
    agents: &Collection<Document>,
    instance: &str,
    now: &str,
    limit: u16,
    discovery_id: Option<Uuid>,
    page_query: impl Fn(Option<&str>, Document) -> Vec<Document>,
    page_hint: impl Fn() -> Option<Hint>,
) -> Result<Vec<AgentId>, S::StoreError> {
    let membership = ownership.membership().await.map_err(failure)?;
    let mut last = None;
    let mut result = Vec::new();
    let mut foreign_owner = 0;
    let mut active_claim = 0;
    let mut assigned_elsewhere = 0;
    let mut scanned = 0;
    loop {
        let projection = doc! {
            "_id": 1,
            "sandbox_id": 1,
            "work_lease_expires_at": 1,
            effects::WORK_EPOCH: 1,
        };
        let pipeline = page_query(last.as_deref(), projection);
        let mut aggregate = agents.aggregate(pipeline);
        if let Some(hint) = page_hint() {
            aggregate = aggregate.hint(hint);
        }
        let rows: Vec<Document> = aggregate
            .await
            .map_err(failure)?
            .try_collect()
            .await
            .map_err(failure)?;
        if rows.is_empty() {
            break;
        }
        let ids = rows
            .iter()
            .map(|row| row.get_str("_id").map(str::to_owned))
            .collect::<Result<Vec<_>, _>>()
            .map_err(failure)?;
        last = ids.last().cloned();
        let owners: Vec<Document> = ownership
            .owners
            .find(doc! {"_id": {"$in": &ids}, "instance_id": {"$type": "string"}})
            .await
            .map_err(failure)?
            .try_collect()
            .await
            .map_err(failure)?;
        let owners: BTreeMap<_, _> = owners
            .iter()
            .map(|row| {
                records::owner_from(row, S::require_version)
                    .map(|owner| (owner.token.agent_id.clone(), owner))
            })
            .collect::<Result<_, _>>()
            .map_err(failure)?;
        for (id, row) in ids.into_iter().zip(rows) {
            scanned += 1;
            let id = AgentId(id);
            let owner = owners.get(&id);
            let work = if let Some(owner) = discovery_live_owner(owner, membership.now_ms) {
                owned_work(
                    &owner.token.instance_id,
                    instance,
                    row.get_i64(effects::WORK_EPOCH).ok(),
                    owner.token.epoch,
                    row.get_str("work_lease_expires_at").ok(),
                    now,
                )
            } else {
                let parent = SandboxId(row.get_str("sandbox_id").map_err(failure)?.to_owned());
                let assigned = ownership
                    .preferred_member(&parent, &membership)
                    .map_err(failure)?;
                // An expired local owner still occupies its slot until
                // release or transfer. Reclaiming it reserves no new slot.
                unowned_work(
                    assigned,
                    instance,
                    membership.now_ms,
                    owner.map(|owner| owner.token.instance_id.as_str()),
                )
            };
            match work {
                DiscoveredWork::Take => {}
                DiscoveredWork::ForeignOwner => foreign_owner += 1,
                DiscoveredWork::ActiveClaim => active_claim += 1,
                DiscoveredWork::AssignedElsewhere => assigned_elsewhere += 1,
            }
            let Some(candidate) = discovered_candidate(work, id) else {
                continue;
            };
            result.push(candidate);
            if page_is_full(result.len(), usize::from(limit)) {
                break;
            }
        }
        if page_is_full(result.len(), usize::from(limit)) {
            break;
        }
    }
    tracing::debug!(target: "agent_scheduler_failure", parent: None,
        discovery_id = discovery_id.map(tracing::field::display), scanned, foreign_owner, active_claim, assigned_elsewhere,
        candidates = result.len(), "Agent discovery ownership filter completed"
    );
    Ok(result)
}

// formal: no decision — Preserve the observation failure's text in the application's unavailable error.
fn failure<E: std::fmt::Display, StoreError: MemberWriteError>(error: E) -> StoreError {
    StoreError::unavailable(error.to_string())
}
