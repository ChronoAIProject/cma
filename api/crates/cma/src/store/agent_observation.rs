//! Read-only observation custody; never grants native or lifecycle effects.
mod acquisition;
mod lease;
mod output_generation;
use super::sandbox_mongo::MongoSandboxStore;
use futures_util::TryStreamExt;
use layer2_core::{
    agent_ownership::{Member, Membership, OwnershipCoordinator, PROTOCOL_VERSION},
    resource_access::ResourceAccessStore,
    sandbox::{agent_observation::*, store::AgentStore, AgentReadError},
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::{collections::BTreeMap, sync::Arc, time::Duration};
use tokio::time::Instant;

pub(crate) const COLLECTION: &str = "agent_read_observers_v1";
const LEASE_MS: i64 = 15_000;

pub(crate) struct MongoAgentObservation {
    source: Arc<MongoSandboxStore>,
    leases: Collection<Document>,
    members: Collection<Document>,
    coordinator: Arc<OwnershipCoordinator>,
}

pub(crate) struct ObservationDestination {
    pub member: Member,
    pub authority: Arc<AgentObservationAuthority>,
    pub reselected: bool,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum ObservationDestinationError {
    #[error("observation member unavailable")]
    MemberUnavailable,
    #[error(transparent)]
    Dependency(#[from] AgentReadError),
}

impl MongoAgentObservation {
    pub(crate) async fn open(
        source: Arc<MongoSandboxStore>,
        coordinator: Arc<OwnershipCoordinator>,
    ) -> Result<Arc<Self>, AgentReadError> {
        let database = source.agents.namespace().db;
        let database = source.client.database(&database);
        super::schema::initialize_collections(&database, &[COLLECTION])
            .await
            .map_err(unavailable)?;
        // The implicit unique _id index is the only access path. Epoch rows
        // retain their watermark; correctness never relies on TTL cleanup.
        Ok(Arc::new(Self {
            leases: super::durability::majority_collection(&database, COLLECTION),
            members: super::durability::majority_collection(
                &database,
                super::agent_ownership::MEMBERS,
            ),
            source,
            coordinator,
        }))
    }

    pub(crate) async fn destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        self.resolve_destination(id, created_at, true).await
    }

    pub(crate) async fn peer_destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        self.resolve_destination(id, created_at, false).await
    }

    async fn resolve_destination(
        &self,
        id: &AgentId,
        created_at: &str,
        allow_acquisition: bool,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        let started = Instant::now();
        if !self.coordinator.is_ready() {
            return Err(ObservationDestinationError::MemberUnavailable);
        }
        let membership = self.observation_membership().await?;
        let mut replace = None;
        if let Some(row) = self
            .leases
            .find_one(doc! {"_id": id.as_str()})
            .await
            .map_err(unavailable)?
        {
            let retained = lease::read(&row)?;
            if retained.token.created_at != created_at {
                return Err(unavailable("read custody incarnation changed").into());
            }
            if retained.expires > membership.now_ms {
                let token = retained.token.clone();
                match lease::destination(retained, created_at, &membership, started) {
                    Err(ObservationDestinationError::MemberUnavailable) if allow_acquisition => {
                        replace = Some(token);
                    }
                    result => return result,
                }
            }
        }
        // A forwarded request verifies custody chosen by ingress. Replacing an
        // owner here could turn one public attempt into two acquisition flows.
        if !allow_acquisition {
            return Err(ObservationDestinationError::MemberUnavailable);
        }
        // Reuse the native owner's placement when it exists, but do not acquire
        // or renew a native effect lease merely to read a stopped Agent's log.
        let native = layer2_core::agent_ownership::bounded(self.coordinator.store.owner(id))
            .await
            .map_err(unavailable)?;
        let parent = self
            .source
            .get_agent(id)
            .await
            .map_err(unavailable)?
            .filter(|agent| agent.created_at == created_at)
            .ok_or_else(|| unavailable("read custody incarnation changed"))?
            .sandbox_id;
        let preferred = crate::agent_manager::shard_router::preferred_member(&parent, &membership)
            .map_err(unavailable)?;
        let selected = native
            .as_ref()
            .and_then(|owner| lease::serving_member(&owner.token.instance_id, &membership))
            .or(preferred)
            .ok_or(ObservationDestinationError::MemberUnavailable)?;
        let row = self
            .acquire(id, created_at, &selected.instance_id, replace.as_ref())
            .await?;
        let current_membership = self.observation_membership().await?;
        if !self.coordinator.is_ready() {
            return Err(ObservationDestinationError::MemberUnavailable);
        }
        let mut destination =
            lease::destination(lease::read(&row)?, created_at, &current_membership, started)?;
        destination.reselected =
            replace.is_some_and(|previous| previous != destination.authority.token);
        Ok(destination)
    }

    async fn observation_membership(&self) -> Result<Membership, AgentReadError> {
        let membership = layer2_core::agent_ownership::bounded(self.coordinator.store.membership())
            .await
            .map_err(unavailable)?;
        membership.require_compatible().map_err(unavailable)?;
        Ok(membership)
    }

    async fn moved_native_owners(
        &self,
        ids: &[AgentId],
    ) -> Result<std::collections::BTreeSet<String>, AgentReadError> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let database = self
            .source
            .client
            .database(&self.source.agents.namespace().db);
        let rows: Vec<Document> = database
            .collection(super::agent_ownership::OWNERS)
            .find(doc! {
                "_id": {"$in": ids.iter().map(AgentId::as_str).collect::<Vec<_>>()},
                "instance_id": {"$ne": &self.coordinator.instance_id},
                "$expr": {"$gt": ["$expires_at", "$$NOW"]},
            })
            .projection(doc! {"_id": 1})
            .batch_size(ids.len() as u32 + 1)
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        rows.into_iter()
            .map(|row| row.get_str("_id").map(str::to_owned).map_err(unavailable))
            .collect()
    }

    async fn refresh_inner(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        if tokens.len() > MAX_OBSERVATION_COHORT || !self.coordinator.is_ready() {
            return Err(unavailable("invalid observation cohort"));
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        if tokens
            .iter()
            .any(|token| token.instance_id != self.coordinator.instance_id)
        {
            return Err(unavailable("observation belongs to a peer"));
        }
        let started = Instant::now();
        // Member incarnations are single-use. Allocate each refresh round under
        // the same live incarnation that its per-Agent observation tokens name.
        let round = self.members.find_one_and_update(
            doc! {"_id": &self.coordinator.instance_id, "draining": false, "protocol": i64::from(PROTOCOL_VERSION),
                "$expr": {"$gt": ["$expires_at", "$$NOW"]}},
            doc! {"$inc": {"observation_refresh_round": 1_i64}},
        )
        .return_document(mongodb::options::ReturnDocument::After)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("observation member has expired"))?
        .get_i64("observation_refresh_round").map_err(unavailable)?;
        let prior_round =
            doc! {"$convert": {"input": "$round", "to": "long", "onError": 0, "onNull": 0}};
        let round_text = round.to_string();
        let filters: Vec<_> = tokens.iter().map(lease::filter).collect::<Result<_, _>>()?;
        self.leases
            .update_many(
                doc! {"$or": &filters, "$expr": {"$and": [
                    {"$gt": ["$expires_at", "$$NOW"]}, {"$lte": ["$next_refresh_at", "$$NOW"]},
                    {"$lt": [prior_round, round]}
                ]}},
                vec![doc! {"$set": {
                    "expires_at": {"$add": ["$$NOW", LEASE_MS]},
                    "next_refresh_at": {"$add": ["$$NOW", 1000_i64]}, "round": &round_text,
                }}],
            )
            .await
            .map_err(unavailable)?;
        let rows: Vec<Document> = self
            .leases
            .aggregate([
                doc! {"$match": {"$or": filters}},
                doc! {"$set": {"observed_at": "$$NOW"}},
            ])
            .batch_size(tokens.len() as u32 + 1)
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        let mut retained = BTreeMap::new();
        for row in rows {
            let now = row
                .get_datetime("observed_at")
                .map_err(unavailable)?
                .timestamp_millis();
            let value = lease::read(&row)?;
            let claimed = row.get_str("round").map_err(unavailable)? == round_text;
            let id = value.token.agent_id.to_string();
            if retained.insert(id, (value, now, claimed)).is_some() {
                return Err(unavailable("duplicate read custody"));
            }
        }
        let ids: Vec<_> = tokens
            .iter()
            .filter(|token| {
                retained
                    .get(token.agent_id.as_str())
                    .is_some_and(|(lease, now, claimed)| {
                        *claimed && lease.token == **token && lease.expires > *now
                    })
            })
            .map(|token| token.agent_id.clone())
            .collect();
        if !self.coordinator.is_ready() {
            return Err(unavailable("member expired during observation"));
        }
        let moved = self.moved_native_owners(&ids).await?;
        let snapshots = self
            .source
            .agent_observation_snapshots(&ids)
            .await
            .map_err(unavailable)?;
        if snapshots.len() != ids.len() {
            return Err(unavailable("incomplete observation cohort"));
        }
        let mut snapshots: BTreeMap<_, _> = ids
            .into_iter()
            .map(|id| id.to_string())
            .zip(snapshots)
            .collect();
        tokens
            .iter()
            .map(|token| {
                let Some((lease, now, claimed)) = retained.remove(token.agent_id.as_str()) else {
                    return Ok(AgentObservationRefresh {
                        token: token.clone(),
                        until: started,
                        snapshot: None,
                    });
                };
                let remaining = lease.expires.saturating_sub(now).max(0) as u64;
                let snapshot = if moved.contains(token.agent_id.as_str()) {
                    Some(Err(unavailable("native placement changed; reconnect")))
                } else if claimed {
                    Some(
                        snapshots
                            .remove(token.agent_id.as_str())
                            .ok_or_else(|| unavailable("claimed snapshot absent"))?
                            .map_err(|error| AgentReadError::Access(error.into())),
                    )
                } else {
                    None
                };
                Ok(AgentObservationRefresh {
                    token: lease.token,
                    until: started + Duration::from_millis(remaining),
                    snapshot,
                })
            })
            .collect()
    }
}

#[async_trait::async_trait]
impl AgentObservationStore for MongoAgentObservation {
    fn ready(&self) -> bool {
        self.coordinator.is_ready()
    }
    async fn commands(
        &self,
        ids: &[layer2_core::ids::AgentResponseId],
    ) -> Result<
        Vec<Result<layer2_core::sandbox::agent_observation::ObservedCommand, AgentReadError>>,
        AgentReadError,
    > {
        if ids.is_empty() || ids.len() > MAX_OBSERVATION_COHORT || !self.coordinator.is_ready() {
            return Err(unavailable("invalid command cohort"));
        }
        let ids_bson: Vec<_> = ids.iter().map(|id| id.as_str()).collect();
        let mut rows = self
            .source
            .agent_commands
            .find(doc! {"response_id":{"$in":ids_bson}})
            .limit(ids.len() as i64 + 1)
            .batch_size(ids.len() as u32 + 1)
            .max_time(Duration::from_secs(2))
            .await
            .map_err(unavailable)?;
        let mut records = BTreeMap::new();
        let mut bytes = 0usize;
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            bytes = bytes.saturating_add(row.to_vec().map_err(unavailable)?.len());
            if bytes > MAX_PAGE_BYTES {
                return Err(unavailable("command observation byte budget"));
            }
            let record = super::agent_commands::records::read(&row).map_err(unavailable)?;
            let id = record
                .receipt
                .response_id
                .clone()
                .ok_or_else(|| unavailable("command response absent"))?;
            let review_required = super::agent_commands::command_requires_review(&record, &row);
            let command = layer2_core::sandbox::agent_observation::ObservedCommand {
                record,
                review_required,
            };
            if records.insert(id, command).is_some() {
                return Err(unavailable("duplicate response command"));
            }
        }
        Ok(ids
            .iter()
            .map(|id| records.get(id).cloned().ok_or(AgentReadError::NotFound))
            .collect())
    }
    async fn source_generation(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<Option<Vec<u8>>, layer2_core::sandbox::store::SandboxStoreError> {
        use layer2_core::sandbox::store::SandboxStoreError;
        use sha2::{Digest, Sha256};
        let row = self
            .source
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::NotFound)?;
        if super::agents::read_agent(&row)? != *agent {
            return Ok(None);
        }
        // Exact retained metadata includes format, source/proof generations and
        // quarantine. No cached result survives a metadata change or adoption.
        Ok(Some(
            Sha256::digest(
                row.to_vec()
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            )
            .to_vec(),
        ))
    }
    async fn output_generation(
        &self,
        agent: &layer2_core::sandbox::Agent,
    ) -> Result<Option<Vec<u8>>, layer2_core::sandbox::store::SandboxStoreError> {
        output_generation::read(&self.source, agent).await
    }
    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<
        Vec<Result<layer2_core::resource_access::ResourceAccessSnapshot, AgentReadError>>,
        AgentReadError,
    > {
        if tokens.len() > MAX_OBSERVATION_COHORT || !self.coordinator.is_ready() {
            return Err(unavailable("invalid release cohort"));
        }
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let filters: Vec<_> = tokens.iter().map(lease::filter).collect::<Result<_, _>>()?;
        let rows: Vec<Document> = self
            .leases
            .find(doc! {"$or": filters, "$expr": {"$gt": ["$expires_at", "$$NOW"]}})
            .batch_size(tokens.len() as u32 + 1)
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        let current: BTreeMap<_, _> = rows
            .iter()
            .map(|row| {
                lease::read(row).map(|lease| (lease.token.agent_id.to_string(), lease.token))
            })
            .collect::<Result<_, _>>()?;
        let ids: Vec<_> = tokens
            .iter()
            .filter(|token| {
                token.instance_id == self.coordinator.instance_id
                    && current.get(token.agent_id.as_str()) == Some(token)
            })
            .map(|token| token.agent_id.clone())
            .collect();
        let moved = self.moved_native_owners(&ids).await?;
        let snapshots = self
            .source
            .agent_observation_snapshots(&ids)
            .await
            .map_err(unavailable)?;
        let mut snapshots: BTreeMap<_, _> = ids
            .into_iter()
            .map(|id| id.to_string())
            .zip(snapshots)
            .collect();
        if !self.coordinator.is_ready() {
            return Err(unavailable("member expired before release"));
        }
        Ok(tokens
            .iter()
            .map(|token| {
                if moved.contains(token.agent_id.as_str()) {
                    return Err(unavailable("native placement changed; reconnect"));
                }
                let snapshot = snapshots
                    .remove(token.agent_id.as_str())
                    .ok_or_else(|| unavailable("read epoch changed"))?
                    .map_err(|error| AgentReadError::Access(error.into()))?;
                if snapshot
                    .lineage
                    .agent
                    .as_ref()
                    .is_none_or(|agent| agent.created_at != token.created_at)
                {
                    return Err(AgentReadError::NotFound);
                }
                Ok(snapshot)
            })
            .collect())
    }

    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        tokio::time::timeout(Duration::from_secs(2), self.refresh_inner(tokens))
            .await
            .map_err(|_| {
                tracing::warn!(target: "cma.agent_observation",
                    reason = "mongo_refresh_timeout", agents = tokens.len(),
                    "Agent observation refresh exceeded its Mongo deadline");
                unavailable("observation timed out")
            })?
    }
}

fn unavailable(error: impl std::fmt::Display) -> AgentReadError {
    AgentReadError::Unavailable(format!("read observation: {error}"))
}
