//! Scan past peers' work without starving local work or old claimed steps.
use super::super::sandbox_mongo::MongoSandboxStore;
use super::*;
use layer2_core::agent_ownership::ParentPlacement;
use layer2_core::sandbox::store::{
    AgentConnectionRecoveryCandidate, AgentWorkDiscovery, Page, PageRequest, SandboxStoreError,
    MAX_PAGE_SIZE,
};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

impl MongoSandboxStore {
    pub(in crate::store) async fn discover_agent_connections(
        &self,
        page: &PageRequest,
        buckets: Option<&[u16]>,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        if page.limit == 0 || page.limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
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
            if buckets.is_empty() {
                return Ok(Page {
                    items: Vec::new(),
                    next: None,
                });
            }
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
            .limit(i64::from(page.limit) + 1)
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
        let has_more = items.len() > usize::from(page.limit);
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
        let membership = ownership.membership().await.map_err(failure)?;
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
                        "record.work.step": 1,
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
                let skip = if let Some(owner) =
                    owner.filter(|owner| owner.expires_at_ms > membership.now_ms)
                {
                    if owner.token.instance_id != instance {
                        foreign_owner += 1;
                        Some("foreign_owner")
                    } else {
                        let same_claim = row.get_i64(effects::WORK_EPOCH).ok()
                            == i64::try_from(owner.token.epoch).ok();
                        if same_claim
                            && row
                                .get_str("work_lease_expires_at")
                                .is_ok_and(|expiry| expiry > now)
                        {
                            active_claim += 1;
                            Some("active_claim")
                        } else {
                            None
                        }
                    }
                } else {
                    let parent = layer2_core::SandboxId(
                        row.get_str("sandbox_id").map_err(failure)?.to_owned(),
                    );
                    let assigned = ownership
                        .preferred_member(&parent, &membership)
                        .map_err(failure)?;
                    if assigned.is_some_and(|member| {
                        member.instance_id == instance && member.can_claim(membership.now_ms)
                    }) {
                        None
                    } else {
                        assigned_elsewhere += 1;
                        Some("assigned_elsewhere")
                    }
                };
                if tracing::enabled!(target: "agent_scheduler_failure", tracing::Level::DEBUG)
                    && row
                        .get_document("record")
                        .ok()
                        .and_then(|record| record.get_document("work").ok())
                        .and_then(|work| work.get_str("step").ok())
                        == Some("wait_for_workspace")
                {
                    let agent_hash = format!("{:x}", Sha256::digest(id.as_str().as_bytes()));
                    tracing::debug!(target: "agent_scheduler_failure", parent: None,
                        discovery_id = discovery_id.map(tracing::field::display), agent_hash, decision = skip.unwrap_or("candidate"), "Observed Workspace wait during Agent discovery"
                    );
                }
                if skip.is_some() {
                    continue;
                }
                result.push(id);
                if result.len() >= usize::from(limit) {
                    break;
                }
            }
            if result.len() >= usize::from(limit) {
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
