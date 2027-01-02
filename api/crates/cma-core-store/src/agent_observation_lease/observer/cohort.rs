//! Refresh and release the read custody of many Agents with one read of each collection.
use super::{custody_facts, rules::*, token_facts, Retained, Snapshots};
use crate::{
    agent_observation_lease::{
        custody::{expire_observers, filter, LEASE_MS},
        read, unavailable,
    },
    agent_observation_refresh_round::allocate_refresh_round,
    CoreStore,
};
use futures_util::{future::BoxFuture, TryStreamExt};
use layer2_core::{
    ids::AgentId,
    resource_access::{ResourceAccessSnapshot, ResourceAccessStoreError},
    sandbox::{
        agent_observation::{
            AgentObservationRefresh, AgentObservationToken, MAX_OBSERVATION_COHORT,
        },
        AgentReadError,
    },
};
use mongodb::bson::{doc, Document};
use std::{
    collections::{btree_map::Entry, BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::time::Instant;

/// Read these Agents with the access that each one gives.
/// Return exactly one answer per Agent, in the order in which the Agents were supplied.
pub type ReadSnapshots<S> = for<'a> fn(&'a S, &'a [AgentId]) -> BoxFuture<'a, Snapshots>;

/// The rows of the store, and what the application still owns of a cohort.
pub struct CohortSource<'a, S> {
    pub store: &'a S,
    pub core: &'a CoreStore,
    /// The member as which this process serves reads.
    pub instance: &'a str,
    pub protocol: i64,
    /// The collection of the registered members.
    pub members: &'a str,
    /// The collection of the native owners.
    pub owners: &'a str,
    /// Whether this process still is a confirmed member.
    pub confirmed_member: fn(&S) -> bool,
    pub snapshots: ReadSnapshots<S>,
}

// formal: no decision — Report that this reader has no custody of the Agent any more.
fn expired(token: &AgentObservationToken, started: Instant) -> AgentObservationRefresh {
    AgentObservationRefresh {
        token: token.clone(),
        until: started,
        snapshot: None,
    }
}

// formal: core — Match the exact live custody whose refresh is due and whose round is older. | BSON document and server clock | Use the proved round and the atomic bounds. The returned token is checked by claimed_custody and custody_current. | agent_observation_lease::observer::rules::refresh_guard
fn refresh_filter(filters: &[Document], round: i64) -> Result<Document, AgentReadError> {
    let guard =
        refresh_guard(round).ok_or_else(|| unavailable("invalid observation refresh round"))?;
    let prior_round =
        doc! {"$convert": {"input": "$round", "to": "long", "onError": 0, "onNull": 0}};
    Ok(doc! {"$or": filters, "$expr": {"$and": [
        {"$gt": [guard.expiry, "$$NOW"]}, {"$lte": [guard.refresh, "$$NOW"]},
        {"$lt": [prior_round, guard.round]}
    ]}})
}

// formal: blocked — Match the Agents of this list whose native effects another member owns now. | BSON document | The receiving ownership and its expiry are also checked by moved_to_peer. | observation_reads::a_moved_agent_leaves_its_reader
fn moved_filter(ids: &[AgentId], instance: &str) -> Document {
    doc! {
        "_id": {"$in": ids.iter().map(AgentId::as_str).collect::<Vec<_>>()},
        "instance_id": {"$ne": instance},
        "$expr": {"$gt": ["$expires_at", "$$NOW"]},
    }
}

/// End the read custody of the Agents that another member owns now. The answer names the Agents
/// that stay with this reader, and those that moved.
// formal: core — End custody only for requested Agents held now by a different member. | MongoDB driver, BSON getters and server clock | An empty list reads nothing. The receiving ownership and its expiry are checked against the time on the same row. Also decided by agent_observation_lease::observer::rules::listed_at. | agent_observation_lease::observer::rules::moved_to_peer
async fn retire_moved<S: Sync>(
    source: &CohortSource<'_, S>,
    ids: Vec<AgentId>,
    tokens: &[AgentObservationToken],
) -> Result<(Vec<AgentId>, Vec<String>), AgentReadError> {
    if ids.is_empty() {
        return Ok((ids, Vec::new()));
    }
    let requested: Vec<_> = ids.iter().map(ToString::to_string).collect();
    let rows: Vec<Document> = source
        .core
        .database()
        .collection::<Document>(source.owners)
        .aggregate([
            doc! {"$match": moved_filter(&ids, source.instance)},
            doc! {"$project": {"_id": 1, "instance_id": 1, "expires_at": 1, "observed_at": "$$NOW"}},
        ])
        .batch_size(ids.len() as u32 + 1)
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    let mut moved = BTreeSet::new();
    for row in &rows {
        let id = row.get_str("_id").map_err(unavailable)?;
        let instance = row.get_str("instance_id").ok();
        let expires = row
            .get_datetime("expires_at")
            .ok()
            .map(|time| time.timestamp_millis());
        let now = row
            .get_datetime("observed_at")
            .ok()
            .map(|time| time.timestamp_millis());
        if moved_to_peer(&requested, id, source.instance, instance, expires, now) {
            moved.insert(id.to_owned());
        }
    }
    if moved.is_empty() {
        return Ok((ids, Vec::new()));
    }
    let observers = source.core.observation_rows();
    expire_observers(&observers, source.instance, tokens, &moved).await?;
    let moved: Vec<_> = moved.into_iter().collect();
    let mut staying = Vec::with_capacity(ids.len());
    for id in ids {
        if listed_at(&moved, id.as_str()).is_none() {
            staying.push(id);
        }
    }
    Ok((staying, moved))
}

// formal: core — Read each stored custody once. | BSON getters | The first unreadable or repeated row is refused. | agent_observation_lease::observer::rules::listed_at
fn retained_rows(
    rows: &[Document],
) -> Result<(Vec<String>, Vec<Option<Retained>>), AgentReadError> {
    let (mut agents, mut retained) = (Vec::new(), Vec::new());
    for row in rows {
        let now = row
            .get_datetime("observed_at")
            .map_err(unavailable)?
            .timestamp_millis();
        let lease = read(row)?;
        let round = row.get_str("round").map_err(unavailable)?.to_owned();
        let agent = lease.token.agent_id.to_string();
        if listed_at(&agents, &agent).is_some() {
            return Err(unavailable("duplicate read custody"));
        }
        agents.push(agent);
        retained.push(Some(Retained { lease, now, round }));
    }
    Ok((agents, retained))
}

/// Refresh the custody of this reader and read the Agents whose refresh is due.
// formal: blocked — Refuse a refresh that takes longer than two seconds. | Tokio timeout | The library compares the time; the refusal is logged once and every other answer is returned unchanged. | observation_reads::a_slow_refresh_is_refused
pub async fn refresh<S: Sync>(
    source: &CohortSource<'_, S>,
    tokens: &[AgentObservationToken],
) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
    let refreshed = tokio::time::timeout(Duration::from_secs(2), refresh_cohort(source, tokens));
    refreshed.await.unwrap_or_else(|_| {
        tracing::warn!(target: "cma.agent_observation",
            reason = "mongo_refresh_timeout", agents = tokens.len(),
            "Agent observation refresh exceeded its Mongo deadline");
        Err(unavailable("observation timed out"))
    })
}

// formal: core — Answer every token with its lost, kept or newly read custody. | MongoDB driver, clock and the access reader of the application | Member incarnations are single-use, so each round is allocated under the incarnation that its tokens name. A confirmed loss of membership ends the custody of the whole cohort. Also decided by agent_observation_lease::observer::rules::cohort_admitted, agent_observation_lease::observer::rules::own_cohort, agent_observation_lease::observer::rules::claimed_custody, agent_observation_lease::observer::rules::custody_current, agent_observation_lease::observer::rules::complete_cohort. | agent_observation_lease::observer::rules::refresh_step
async fn refresh_cohort<S: Sync>(
    source: &CohortSource<'_, S>,
    tokens: &[AgentObservationToken],
) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
    if !cohort_admitted(
        (source.confirmed_member)(source.store),
        tokens.len(),
        0,
        MAX_OBSERVATION_COHORT,
    ) {
        return Err(unavailable("invalid observation cohort"));
    }
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let asked: Vec<_> = tokens.iter().map(token_facts).collect();
    if !own_cohort(&asked, source.instance) {
        return Err(unavailable("observation belongs to a peer"));
    }
    let started = Instant::now();
    let until = started + Duration::from_secs(2);
    let members = source.core.named_rows(source.members);
    let round = allocate_refresh_round(&members, source.instance, source.protocol, until);
    let Some(round) = round.await? else {
        return Ok(tokens.iter().map(|token| expired(token, started)).collect());
    };
    let round_text = round.to_string();
    let filters: Vec<_> = tokens.iter().map(filter).collect::<Result<_, _>>()?;
    source
        .core
        .observation_rows()
        .update_many(
            refresh_filter(&filters, round)?,
            vec![doc! {"$set": {
                "expires_at": {"$add": ["$$NOW", LEASE_MS]},
                "next_refresh_at": {"$add": ["$$NOW", 1000_i64]}, "round": &round_text,
            }}],
        )
        .await
        .map_err(unavailable)?;
    let rows: Vec<Document> = source
        .core
        .observation_rows()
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
    let (agents, mut retained) = retained_rows(&rows)?;
    let mut ids = Vec::new();
    for (token, asked) in tokens.iter().zip(asked) {
        let Some(index) = listed_at(&agents, asked.agent) else {
            continue;
        };
        let row = retained[index].as_ref();
        let held = row.map(|row| token_facts(&row.lease.token));
        if !custody_current(held, asked, source.instance) {
            retained[index] = None;
            continue;
        }
        if claimed_custody(row.map(custody_facts), asked, &round_text) {
            ids.push(token.agent_id.clone());
        }
    }
    if !cohort_admitted(
        (source.confirmed_member)(source.store),
        tokens.len(),
        0,
        MAX_OBSERVATION_COHORT,
    ) {
        return Err(unavailable("member expired during observation"));
    }
    let (ids, moved) = retire_moved(source, ids, tokens).await?;
    for agent in &moved {
        if let Some(index) = listed_at(&agents, agent) {
            retained[index] = None;
        }
    }
    let snapshots = (source.snapshots)(source.store, &ids)
        .await
        .map_err(unavailable)?;
    let mut snapshots = by_agent(ids, snapshots)?;
    let mut answers = Vec::with_capacity(tokens.len());
    for token in tokens {
        let agent = token.agent_id.as_str();
        let row = listed_at(&agents, agent).and_then(|index| retained[index].take());
        let snapshot = snapshots.remove(agent);
        let step = refresh_step(
            row.as_ref().map(custody_facts),
            &round_text,
            snapshot.is_some(),
        );
        let token = row.map_or_else(|| token.clone(), |row| row.lease.token);
        answers.push(match step {
            RefreshStep::Expired => expired(&token, started),
            RefreshStep::Missing => return Err(unavailable("claimed snapshot absent")),
            RefreshStep::Kept(left) => AgentObservationRefresh {
                token,
                until: started + Duration::from_millis(left),
                snapshot: None,
            },
            RefreshStep::Read(left) => AgentObservationRefresh {
                token,
                until: started + Duration::from_millis(left),
                snapshot: snapshot
                    .map(|read| read.map_err(|error| AgentReadError::Access(error.into()))),
            },
        });
    }
    Ok(answers)
}

type AccessAnswer = Result<ResourceAccessSnapshot, ResourceAccessStoreError>;

// formal: core — Pair exactly one answer to each requested Agent, and refuse a successful answer for a different or absent Agent. | Layer 2 access snapshot and Rust map | The callback's positional errors keep their original payloads. The requested and answered counts also agree by agent_observation_lease::observer::rules::complete_cohort. The map's occupied entry refuses a repeated Agent in observation_reads::only_answers_for_the_requested_agents_are_paired. | agent_observation_lease::observer::rules::snapshot_answers_agent
fn by_agent(
    ids: Vec<AgentId>,
    snapshots: Vec<AccessAnswer>,
) -> Result<BTreeMap<String, AccessAnswer>, AgentReadError> {
    if !complete_cohort(ids.len(), snapshots.len()) {
        return Err(unavailable("incomplete observation cohort"));
    }
    let mut answers = BTreeMap::new();
    for (id, snapshot) in ids.into_iter().zip(snapshots) {
        let agent = snapshot.as_ref().map(|snapshot| {
            snapshot
                .lineage
                .agent
                .as_ref()
                .map(|agent| agent.id.as_str())
        });
        if !snapshot_answers_agent(id.as_str(), agent.map_err(|_| ())) {
            return Err(unavailable(
                "observation snapshot does not name the requested Agent",
            ));
        }
        let Entry::Vacant(answer) = answers.entry(id.to_string()) else {
            return Err(unavailable("duplicate observation request"));
        };
        answer.insert(snapshot);
    }
    Ok(answers)
}

/// Read the Agents again just before their content is released.
// formal: core — Release only what this reader still holds. | MongoDB driver and the access reader of the application | Every token gets its own answer. Also decided by agent_observation_lease::observer::rules::cohort_admitted, agent_observation_lease::observer::rules::listed_at. | agent_observation_lease::observer::rules::custody_current
pub async fn fresh_snapshots<S: Sync>(
    source: &CohortSource<'_, S>,
    tokens: &[AgentObservationToken],
) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
    if !cohort_admitted(
        (source.confirmed_member)(source.store),
        tokens.len(),
        0,
        MAX_OBSERVATION_COHORT,
    ) {
        return Err(unavailable("invalid release cohort"));
    }
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    let filters: Vec<_> = tokens.iter().map(filter).collect::<Result<_, _>>()?;
    let rows: Vec<Document> = source
        .core
        .observation_rows()
        .find(doc! {"$or": filters, "$expr": {"$gt": ["$expires_at", "$$NOW"]}})
        .batch_size(tokens.len() as u32 + 1)
        .await
        .map_err(unavailable)?
        .try_collect()
        .await
        .map_err(unavailable)?;
    let (mut agents, mut current) = (Vec::new(), Vec::new());
    for row in &rows {
        let lease = read(row)?;
        agents.push(lease.token.agent_id.to_string());
        current.push(lease.token);
    }
    let mut ids = Vec::new();
    for token in tokens {
        let asked = token_facts(token);
        let stored = listed_at(&agents, asked.agent).map(|index| token_facts(&current[index]));
        if custody_current(stored, asked, source.instance) {
            ids.push(token.agent_id.clone());
        }
    }
    let (ids, _) = retire_moved(source, ids, tokens).await?;
    let snapshots = (source.snapshots)(source.store, &ids)
        .await
        .map_err(unavailable)?;
    let mut snapshots = by_agent(ids, snapshots)?;
    if !cohort_admitted(
        (source.confirmed_member)(source.store),
        tokens.len(),
        0,
        MAX_OBSERVATION_COHORT,
    ) {
        return Err(unavailable("member expired before release"));
    }
    let mut answers = Vec::with_capacity(tokens.len());
    for token in tokens {
        answers.push(released(snapshots.remove(token.agent_id.as_str()), token));
    }
    Ok(answers)
}

// formal: core — Release the snapshot of the same incarnation only. | Layer 2 access snapshot | A missing snapshot and a refused one keep their own errors. | agent_observation_lease::observer::rules::same_incarnation
fn released(
    snapshot: Option<AccessAnswer>,
    token: &AgentObservationToken,
) -> Result<ResourceAccessSnapshot, AgentReadError> {
    let snapshot = snapshot
        .ok_or_else(|| unavailable("read epoch changed"))?
        .map_err(|error| AgentReadError::Access(error.into()))?;
    let agent = snapshot.lineage.agent.as_ref();
    let stored = agent.map(|agent| agent.created_at.as_str());
    if same_incarnation(stored, &token.created_at) {
        Ok(snapshot)
    } else {
        Err(AgentReadError::NotFound)
    }
}
