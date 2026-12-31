//! Scan past peers' work while keeping local work and recoverable claims discoverable.
use super::super::sandbox_mongo::MongoSandboxStore;
use super::*;
use cma_operation_runner::agent_ownership::effect_owner_rules::{
    discovered_candidate, discovery_live_owner, owned_work, unowned_work, DiscoveredWork,
};
use cma_operation_runner::agent_ownership::member_view_rules::page_is_full;
use cma_operation_runner::discovery::{
    connection_page_has_more, connection_page_read, ConnectionPageRead,
};
use layer2_core::agent_ownership::ParentPlacement;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentWorkDiscovery, Page, PageRequest, SandboxStoreError,
    MAX_PAGE_SIZE,
};
use std::collections::BTreeMap;

impl MongoSandboxStore {
    // formal: core — Use discovery::connection_page_read before opening the Mongo cursor, then use discovery::connection_page_has_more to keep the original continuation. | discovery::connection_page_read
    pub(in crate::store) async fn discover_agent_connections(
        &self,
        page: &PageRequest,
        buckets: Option<&[u16]>,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        let (buckets, row_limit) = match connection_page_read(page.limit, MAX_PAGE_SIZE, buckets) {
            ConnectionPageRead::Invalid => return Err(SandboxStoreError::InvalidPage),
            ConnectionPageRead::Empty => {
                return Ok(Page {
                    items: Vec::new(),
                    next: None,
                });
            }
            ConnectionPageRead::Read { buckets, row_limit } => (buckets, row_limit),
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
        let mut cursor = self
            .agents
            .find(filter)
            .sort(doc! { "_id": 1 })
            .limit(row_limit)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let mut items = Vec::new();
        while cursor
            .advance()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        {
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
            let candidate = match &self.agent_connection_observations {
                Some(cache) => cache.resolve(cursor.current(), validate)?,
                None => validate()?,
            };
            items.push(candidate);
        }
        let has_more = connection_page_has_more(items.len(), page.limit);
        if has_more {
            items.pop();
        }
        let next = has_more.then(|| {
            items
                .last()
                .expect("a bounded connection page has a last item")
                .agent_id
                .to_string()
        });
        read.complete();
        if let Some(pass) = pass.as_mut() {
            pass.complete = true;
        }
        Ok(Page { items, next })
    }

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
        let membership = ownership.membership().await.map_err(failure)?;
        let mut last = None;
        let mut result = Vec::new();
        let mut foreign_owner = 0;
        let mut active_claim = 0;
        let mut assigned_elsewhere = 0;
        let mut scanned = 0;
        loop {
            let pipeline =
                super::super::agent_failure_pacing::discovery::filtered_owned_candidates_pipeline_scoped(
                    self,
                    now,
                    100,
                    last.as_deref(),
                    filter,
                    scope,
                    doc! {
                        "_id": 1,
                        "sandbox_id": 1,
                        "work_lease_expires_at": 1,
                        effects::WORK_EPOCH: 1,
                    },
                );
            let mut aggregate = self.agents.aggregate(pipeline);
            if let Some(hint) = super::super::agent_failure_pacing::discovery::pipeline_hint(scope)
            {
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
                .map(|row| owner_from(row).map(|owner| (owner.token.agent_id.clone(), owner)))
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
                    let parent = layer2_core::SandboxId(
                        row.get_str("sandbox_id").map_err(failure)?.to_owned(),
                    );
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
}

fn failure(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
