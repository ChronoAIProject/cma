//! Bounded indexed pre-probes that narrow Agent work discovery to active arms and filters.
use super::*;
use mongodb::options::Hint;

pub(super) const DUE_WORK_INDEX: &str = "agents_due_work";
pub(super) const PACED_WORK_INDEX: &str = "agents_paced_work";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::store) struct DiscoveryScope {
    pub ordinary: bool,
    pub paced: bool,
    pub inspection_park: bool,
    pub ownership_hints: bool,
}

impl DiscoveryScope {
    pub(in crate::store) fn all(store: &MongoSandboxStore) -> Self {
        Self {
            ordinary: true,
            paced: true,
            inspection_park: store.agent_inspection_parking,
            ownership_hints: store.ownership_retry_hints_active(),
        }
    }

    pub(in crate::store) fn is_empty(self) -> bool {
        !self.ordinary && !self.paced
    }
}

/// Pin the outer discovery scan to the exact matching work index so MongoDB's
/// planner never falls back to `_id_` ordering or multi-index enumeration.
pub(in crate::store) fn pipeline_hint(scope: DiscoveryScope) -> Option<Hint> {
    if scope.ordinary {
        Some(Hint::Name(DUE_WORK_INDEX.into()))
    } else if scope.paced {
        Some(Hint::Name(PACED_WORK_INDEX.into()))
    } else {
        None
    }
}

pub(super) fn pacing_latest(now: &str) -> String {
    layer2_core::seconds_from_rfc3339(now)
        .map(|seconds| {
            layer2_core::rfc3339_at(
                SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.saturating_add(MAX_DELAY)),
            )
        })
        .unwrap_or_else(|| now.to_owned())
}

fn probe_base(now: &str, include_claimed: bool) -> Document {
    let mut filter = doc! {
        "document_schema_version": {"$in": [1_i64, 2_i64]},
        "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
    };
    if !include_claimed {
        filter.insert(
            "$or",
            vec![
                doc! {"work_lease_expires_at": Bson::Null},
                doc! {"work_lease_expires_at": {"$lte": now}},
            ],
        );
    }
    filter
}

pub(super) fn ordinary_probe_filter(now: &str, include_claimed: bool) -> Document {
    let mut filter = probe_base(now, include_claimed);
    filter.insert("work_ready_at", doc! {"$lte": now});
    filter
}

pub(super) fn paced_probe_filter(now: &str, latest: &str, include_claimed: bool) -> Document {
    let mut filter = probe_base(now, include_claimed);
    filter.insert(
        format!("{FIELD}.until"),
        doc! {"$exists": true, "$gt": now, "$lte": latest},
    );
    filter
}

pub(super) fn marker_probe_filter(field: &str) -> Document {
    doc! {
        "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
        field: {"$exists": true},
    }
}

async fn exists(
    collection: &mongodb::Collection<Document>,
    filter: Document,
    index: &str,
) -> Result<bool, SandboxStoreError> {
    collection
        .find_one(filter)
        .hint(Hint::Name(index.into()))
        .projection(doc! {"_id": 1})
        .await
        .map(|row| row.is_some())
        .map_err(unavailable)
}

async fn optional_marker_exists(
    enabled: bool,
    collection: &mongodb::Collection<Document>,
    field: &str,
) -> Result<bool, SandboxStoreError> {
    if !enabled {
        return Ok(false);
    }
    exists(collection, marker_probe_filter(field), DUE_WORK_INDEX).await
}

/// Probe the indexed candidate arms first, then advisory marker presence only
/// when at least one due or paced arm exists. Claims and preflight still
/// revalidate the exact document atomically if a marker is written concurrently.
pub(in crate::store) async fn probe_scope(
    store: &MongoSandboxStore,
    now: &str,
    include_claimed: bool,
) -> Result<DiscoveryScope, SandboxStoreError> {
    let latest = pacing_latest(now);
    let (ordinary, paced) = tokio::try_join!(
        exists(
            &store.agents,
            ordinary_probe_filter(now, include_claimed),
            DUE_WORK_INDEX,
        ),
        exists(
            &store.agents,
            paced_probe_filter(now, &latest, include_claimed),
            PACED_WORK_INDEX,
        ),
    )?;
    if !ordinary && !paced {
        return Ok(DiscoveryScope {
            ordinary: false,
            paced: false,
            inspection_park: false,
            ownership_hints: false,
        });
    }
    let (inspection_park, ownership_hints) = tokio::try_join!(
        optional_marker_exists(
            store.agent_inspection_parking,
            &store.agents,
            crate::store::agent_inspection_park::FIELD,
        ),
        optional_marker_exists(
            store.ownership_retry_hints_active(),
            &store.agents,
            super::ownership::FIELD,
        ),
    )?;
    Ok(DiscoveryScope {
        ordinary,
        paced,
        inspection_park,
        ownership_hints,
    })
}
