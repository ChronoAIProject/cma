//! One fresh snapshot for independent readers of a bounded Agent cohort.
use super::*;
use cma_access::observed_share::observed_share_applies;
use cma_access::store_snapshot::{self, ObservationCohort, ANCESTRY_ROWS};
use layer2_core::{AgentId, SandboxId};
use mongodb::{bson::doc, ClientSession};
use std::collections::{BTreeMap, BTreeSet};

type ResultRow = Result<ResourceAccessSnapshot, ResourceAccessStoreError>;

pub(super) async fn read(
    store: &MongoSandboxStore,
    agents: &[AgentId],
) -> Result<Vec<ResultRow>, ResourceAccessStoreError> {
    match store_snapshot::observation_cohort(agents.len()) {
        ObservationCohort::OverCapacity => return Err(ResourceAccessStoreError::Capacity),
        ObservationCohort::Empty => return Ok(Vec::new()),
        ObservationCohort::Read => {}
    }
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|_| ResourceAccessStoreError::Unavailable)?;
        match read_once(store, agents, &mut session).await {
            Ok(rows) => return Ok(rows),
            Err(ReadError::Domain(error)) => return Err(error),
            Err(ReadError::Driver(error)) if is_transient(&error) => continue,
            Err(ReadError::Driver(_)) => return Err(ResourceAccessStoreError::Unavailable),
        }
    }
    Err(ResourceAccessStoreError::Unavailable)
}

// formal: blocked — Select observed shares for each exact Sandbox and Agent scope. | cross-crate call | cma-access proves observed_share_applies. MongoDB supplies the snapshot, and the adapter decodes its rows in order. | store::sandbox_mongo_integration_tests::resource_access_tests::observation::observation_cohort_matches_individual_facts_and_isolates_absent_and_corrupt_targets
async fn read_once(
    store: &MongoSandboxStore,
    agents: &[AgentId],
    session: &mut ClientSession,
) -> Result<Vec<ResultRow>, ReadError> {
    let ids: BTreeSet<_> = agents.iter().map(AgentId::as_str).collect();
    let pipeline = store_snapshot::observation_lineage(
        &snapshot_lineage::LineageCollections::from(store).names(),
        &agents[0],
        &ids,
    );
    // The existing plan emits six original BSON records per Agent. Keep that
    // representation: joining legal large ancestors into one row can exceed
    // Mongo's document limit. No caller-visible aggregate is inferred here.
    let collection = super::super::snapshot_collection::collection(&store.agents, true);
    let mut cursor = collection
        .aggregate(pipeline)
        .batch_size((ids.len() * ANCESTRY_ROWS + 1) as u32)
        .max_time(std::time::Duration::from_secs(10))
        .session(&mut *session)
        .await?;
    let mut rows = BTreeMap::new();
    let mut group = Vec::with_capacity(ANCESTRY_ROWS);
    let mut bytes = 0;
    while cursor.advance(&mut *session).await? {
        let document = cursor.deserialize_current()?;
        charge(&document, &mut bytes)?;
        group.push(document);
        if group.len() != ANCESTRY_ROWS {
            continue;
        }
        let id = group[0]
            .get_str("_id")
            .map_err(|_| ResourceAccessStoreError::Corrupt)?
            .to_owned();
        if !ids.contains(id.as_str()) || rows.contains_key(&id) {
            return Err(ResourceAccessStoreError::Corrupt.into());
        }
        let target = ResourceTarget::Agent {
            agent_id: AgentId(id.clone()),
        };
        let row = snapshot_lineage::decode(&target, std::mem::take(&mut group)).map(
            |(lineage, policy)| ResourceAccessSnapshot {
                lineage,
                policy,
                shares: Vec::new(),
            },
        );
        rows.insert(id, row);
    }
    if !group.is_empty() {
        return Err(ResourceAccessStoreError::Corrupt.into());
    }
    let roots: BTreeSet<_> = rows
        .values()
        .filter_map(|row| row.as_ref().ok())
        .map(|row| row.lineage.sandbox.id.as_str())
        .collect();
    if !roots.is_empty() {
        let collection =
            super::super::snapshot_collection::collection(&store.resource_shares, true);
        let share_limit = store_snapshot::inventory_share_scan_limit(ids.len())
            .expect("observation has at most one hundred distinct Agents");
        let mut cursor = collection
            .find(store_snapshot::observation_shares(&roots, &ids))
            .sort(doc! {"_id": 1})
            .batch_size(1000)
            .limit(share_limit as i64)
            .max_time(std::time::Duration::from_secs(10))
            .session(&mut *session)
            .await?;
        let mut shares = Vec::new();
        while cursor.advance(&mut *session).await? {
            let document = cursor.deserialize_current()?;
            charge(&document, &mut bytes)?;
            let sandbox = document
                .get_str("sandbox_id")
                .map_err(|_| ResourceAccessStoreError::Corrupt)?;
            let sandbox = SandboxId(sandbox.into());
            shares.push((sandbox.clone(), records::read_share(&sandbox, &document)?));
            if !store_snapshot::observation_shares_allowed(ids.len(), shares.len()) {
                return Err(ResourceAccessStoreError::Capacity.into());
            }
        }
        for (id, row) in &mut rows {
            let Ok(snapshot) = row else { continue };
            let target = ResourceTarget::Agent {
                agent_id: AgentId(id.clone()),
            };
            let scope = match snapshot.scope(&target) {
                Ok(scope) => scope,
                Err(error) => {
                    *row = Err(error);
                    continue;
                }
            };
            snapshot.shares = shares
                .iter()
                .filter(|(sandbox, share)| observed_share_applies(sandbox, &share.selector, &scope))
                .map(|(_, share)| share.clone())
                .collect();
            if let Err(error) = snapshot.scope(&target) {
                *row = Err(error);
            }
        }
    }
    Ok(agents
        .iter()
        .map(|id| {
            rows.get(id.as_str())
                .cloned()
                .unwrap_or(Err(ResourceAccessStoreError::NotFound))
        })
        .collect())
}

fn charge(document: &Document, bytes: &mut usize) -> Result<(), ReadError> {
    let size = document
        .to_vec()
        .map_err(|_| ResourceAccessStoreError::Corrupt)?
        .len();
    *bytes = store_snapshot::observation_budget(*bytes, size)
        .ok_or(ResourceAccessStoreError::Capacity)?;
    Ok(())
}
