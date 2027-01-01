//! Retained report input snapshots and the Sandbox observer inventory.
use std::collections::{BTreeMap, BTreeSet};

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::{
    pool::DB_DEADLINE,
    report_inventory_rules::{
        report_inventory_authority, report_inventory_filters, report_inventory_owner,
        report_inventory_page, report_inventory_page_conflict, report_observation_page,
        InventoryPosition, InventoryRuntime,
    },
    report_lifecycle_rules::ReportStatusClass,
    sandbox_metrics::{MetricsError, ReportQuery, Result, Scope},
    sandbox_usage::SandboxUsage,
    unavailable, ReportingStore, ALLOCATION_STATES,
};

pub struct Inventory<Sandbox> {
    pub state: SandboxUsage,
    pub sandbox: Option<Sandbox>,
    pub sandbox_quarantined: bool,
    pub agent_count: u64,
}

pub struct InventorySandbox<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub revision: u64,
}

pub trait ReportInventorySource: Sync {
    type Sandbox: Send + Sync;
    const QUARANTINE_FIELD: &'static str;

    fn read_state(&self, document: &Document) -> Result<SandboxUsage>;
    fn read_sandbox(&self, document: &Document) -> Result<Self::Sandbox>;
    fn sandbox_identity<'a>(&self, sandbox: &'a Self::Sandbox) -> InventorySandbox<'a>;
    fn sandbox_runtime<'a>(&self, sandbox: &'a Self::Sandbox) -> InventoryRuntime<'a>;
}

// formal: core — Compare the actual live Sandbox owner with the retained state owner before exposing the live record. | crate::report_inventory_rules::report_inventory_owner
pub fn authoritative_sandbox<'a, P: ReportInventorySource>(
    item: &'a Inventory<P::Sandbox>,
    source: &P,
) -> Option<&'a P::Sandbox> {
    item.sandbox.as_ref().filter(|sandbox| {
        report_inventory_owner(
            item.state.owner.as_str(),
            source.sandbox_identity(sandbox).owner,
        )
    })
}

// formal: core — Apply the exact requested statuses, live runtime version and normalized name or Sandbox ID. | crate::report_inventory_rules::report_inventory_filters
pub fn inventory_matches<P: ReportInventorySource>(
    item: &Inventory<P::Sandbox>,
    query: &ReportQuery,
    class: ReportStatusClass,
    source: &P,
) -> bool {
    let filters = &query.filters;
    let known = match class {
        ReportStatusClass::Known(status) => Some(status),
        ReportStatusClass::Unavailable => None,
    };
    let rendered: Vec<_> = filters
        .statuses
        .iter()
        .map(|status| serde_json::to_value(status).ok())
        .collect();
    let wanted: Vec<_> = rendered
        .iter()
        .map(|value| value.as_ref().and_then(serde_json::Value::as_str))
        .collect();
    report_inventory_filters(
        known,
        &wanted,
        item.state.owner.as_str(),
        filters.runtime_version.as_deref(),
        item.sandbox
            .as_ref()
            .map(|sandbox| source.sandbox_runtime(sandbox)),
        item.state.sandbox_id.as_str().as_bytes(),
        item.state.name.trim_start().to_lowercase().as_bytes(),
        filters.search.as_bytes(),
    )
}

impl ReportingStore {
    // formal: core — Use the proved owner and cursor plan and reject any same-Sandbox live owner conflict in the original MongoDB snapshot. | crate::report_inventory_rules::report_inventory_page
    pub async fn inventory_snapshot<P: ReportInventorySource>(
        &self,
        session: &mut ClientSession,
        scope: &Scope,
        query: &ReportQuery,
        after: Option<&str>,
        source: &P,
    ) -> Result<Vec<Inventory<P::Sandbox>>> {
        let Some(page) = report_inventory_page(
            &scope.principal,
            scope.admin,
            query.filters.owner.as_deref(),
            query.filters.sandbox_id.as_deref(),
            after,
        ) else {
            return Ok(Vec::new());
        };
        let mut filter = Document::new();
        if let Some(owner) = page.owner {
            filter.insert("owner", owner);
        }
        match page.position {
            InventoryPosition::EntireScope => {}
            InventoryPosition::After(after) => {
                filter.insert("_id", doc! {"$gt":after});
            }
            InventoryPosition::Exact(id) => {
                filter.insert("_id", id);
            }
        }
        let mut cursor = self
            .collection(ALLOCATION_STATES)
            .find(filter)
            .sort(doc! {"_id":1})
            .limit(i64::from(page.limit))
            .batch_size(page.limit)
            .max_time(DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut states = Vec::new();
        while let Some(document) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            states.push(source.read_state(&document)?);
        }
        let ids: Vec<_> = states
            .iter()
            .map(|state| state.sandbox_id.as_str())
            .collect();
        let state_owners: Vec<_> = states
            .iter()
            .map(|state| (state.sandbox_id.as_str(), state.owner.as_str()))
            .collect();
        let mut sandboxes = BTreeMap::new();
        let mut quarantined = BTreeSet::new();
        let mut cursor = self
            .collection("sandboxes")
            .find(doc! {"_id":{"$in":&ids}})
            .max_time(DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        while let Some(document) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            if document.contains_key(P::QUARANTINE_FIELD) {
                quarantined.insert(document.get_str("_id").map_err(unavailable)?.to_owned());
                continue;
            }
            let sandbox = source.read_sandbox(&document)?;
            let live = source.sandbox_identity(&sandbox);
            if report_inventory_page_conflict(&state_owners, (live.id, live.owner)) {
                return Err(MetricsError::Unavailable);
            }
            sandboxes.insert(live.id.to_owned(), sandbox);
        }
        let mut counts = BTreeMap::new();
        let mut cursor = self
            .collection("agents")
            .aggregate([
                doc! {"$match":{"sandbox_id":{"$in":&ids},"status":{"$ne":"retired"}}},
                doc! {"$group":{"_id":"$sandbox_id","count":{"$sum":1_i64}}},
            ])
            .max_time(DB_DEADLINE)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        while let Some(document) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            counts.insert(
                document.get_str("_id").map_err(unavailable)?.to_owned(),
                document.get_i64("count").map_err(unavailable)? as u64,
            );
        }
        Ok(states
            .into_iter()
            .map(|state| Inventory {
                sandbox: sandboxes.remove(state.sandbox_id.as_str()),
                sandbox_quarantined: quarantined.contains(state.sandbox_id.as_str()),
                agent_count: counts.remove(state.sandbox_id.as_str()).unwrap_or(0),
                state,
            })
            .collect())
    }

    // formal: core — Render the proved home receipt and release predicates with the existing MongoDB quarantine field. | crate::report_inventory_rules::report_observation_page
    pub async fn inventory_observations<P: ReportInventorySource>(
        &self,
        after: Option<&str>,
        source: &P,
    ) -> Result<Vec<P::Sandbox>> {
        let page = report_observation_page(after);
        let mut filter = Document::new();
        filter.insert(page.receipt, doc! {"$ne":Bson::Null});
        filter.insert(page.released, doc! {"$ne":true});
        if let Some(after) = page.after {
            filter.insert("_id", doc! {"$gt":after});
        }
        filter.insert(P::QUARANTINE_FIELD, doc! {"$exists": false});
        let mut cursor = self
            .collection("sandboxes")
            .find(filter)
            .sort(doc! {"_id":1})
            .limit(page.limit)
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?;
        let mut observed = Vec::new();
        while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
            observed.push(source.read_sandbox(&document)?);
        }
        Ok(observed)
    }

    // formal: core — Ask MongoDB to match the proved original Sandbox ID, owner and revision before observer publication. | crate::report_inventory_rules::report_inventory_authority
    pub async fn inventory_authority_unchanged(
        &self,
        original: InventorySandbox<'_>,
    ) -> Result<bool> {
        let authority = report_inventory_authority(original.id, original.owner, original.revision);
        Ok(self
            .collection("sandboxes")
            .find_one(doc! {
                "_id":authority.sandbox_id,"owner":authority.owner,"revision":authority.revision,
            })
            .projection(doc! {"_id":1})
            .max_time(DB_DEADLINE)
            .await
            .map_err(unavailable)?
            .is_some())
    }
}
