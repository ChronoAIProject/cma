//! Reporting collection, index and control setup through the startup recorder.
use std::{future::Future, time::Duration};

use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    IndexModel,
};

use super::usage_reports::{retirement, CHARTS, CONTROL, JOBS, ROWS};
use crate::{
    metric_bindings, metric_rollups,
    report_schema_rules::{
        report_control_seed, report_index_options, report_schema_order, report_sort_pair,
        ReportSchemaPhase,
    },
    sandbox_metrics::{Result, Sort},
    usage_rollups,
};

const COLLECTIONS: &[&str] = &[
    JOBS,
    ROWS,
    CHARTS,
    CONTROL,
    metric_bindings::COLLECTION,
    metric_rollups::COLLECTION,
    usage_rollups::COLLECTION,
];

pub const CONTROL_KEYS: &[&str] = &[
    "admission",
    "observer",
    "rollups",
    "replay",
    "diagnostics",
    retirement::SLOT,
    "report:0",
    "report:1",
    "vm:0",
    "vm:1",
];

struct StaticIndex {
    collection: &'static str,
    keys: &'static [(&'static str, i32)],
    unique: bool,
}

const JOB_AND_ROW_INDEXES: &[StaticIndex] = &[
    StaticIndex {
        collection: JOBS,
        keys: &[("query_hash", 1)],
        unique: true,
    },
    StaticIndex {
        collection: JOBS,
        keys: &[("reserved", 1), ("cleanup_at", 1), ("_id", 1)],
        unique: false,
    },
    StaticIndex {
        collection: JOBS,
        keys: &[("reserved", 1), ("expires_at", 1)],
        unique: false,
    },
    StaticIndex {
        collection: JOBS,
        keys: &[("principal", 1), ("state", 1), ("lease_until", 1)],
        unique: false,
    },
    StaticIndex {
        collection: JOBS,
        keys: &[("state", 1), ("lease_until", 1), ("created_at", 1)],
        unique: false,
    },
    StaticIndex {
        collection: ROWS,
        keys: &[("report_id", 1), ("sandbox_id", 1)],
        unique: true,
    },
    StaticIndex {
        collection: ROWS,
        keys: &[("report_id", 1), ("owner", 1), ("sandbox_id", 1)],
        unique: false,
    },
];

const CHART_INDEXES: &[StaticIndex] = &[
    StaticIndex {
        collection: CHARTS,
        keys: &[
            ("report_id", 1),
            ("metric", 1),
            ("sandbox_id", 1),
            ("chunk", 1),
        ],
        unique: true,
    },
    StaticIndex {
        collection: CHARTS,
        keys: &[
            ("report_id", 1),
            ("metric", 1),
            ("owner", 1),
            ("sandbox_id", 1),
            ("chunk", 1),
        ],
        unique: false,
    },
    StaticIndex {
        collection: CHARTS,
        keys: &[("report_id", 1), ("metric", 1), ("chunk", 1), ("rank", -1)],
        unique: false,
    },
    StaticIndex {
        collection: CHARTS,
        keys: &[
            ("report_id", 1),
            ("group", 1),
            ("metric", 1),
            ("series_id", 1),
            ("chunk", 1),
        ],
        unique: true,
    },
    StaticIndex {
        collection: CHARTS,
        keys: &[
            ("report_id", 1),
            ("group", 1),
            ("metric", 1),
            ("rank", -1),
            ("series_id", 1),
        ],
        unique: false,
    },
];

pub trait ReportSchemaPorts: Sync {
    fn ensure_collections(
        &self,
        names: &'static [&'static str],
    ) -> impl Future<Output = Result<()>> + Send;
    fn register_index(
        &self,
        collection: &'static str,
        index: IndexModel,
    ) -> impl Future<Output = Result<()>> + Send;
    fn prepare_bindings(&self) -> impl Future<Output = Result<()>> + Send;
    fn prepare_allocation_rollups(&self) -> impl Future<Output = Result<()>> + Send;
}

// formal: core — Run the proved schema order through the MongoDB recorder, returning its first error. | crate::report_schema_rules::report_schema_order
pub async fn prepare_report_schema(ports: &impl ReportSchemaPorts) -> Result<()> {
    ports.ensure_collections(COLLECTIONS).await?;
    for phase in report_schema_order() {
        match phase {
            ReportSchemaPhase::CollectionExpiry => {
                for &collection in COLLECTIONS {
                    ports
                        .register_index(
                            collection,
                            report_index_model(doc! {"expires_at": 1}, false, true),
                        )
                        .await?;
                }
            }
            ReportSchemaPhase::JobsAndRows => {
                register_static_indexes(ports, JOB_AND_ROW_INDEXES).await?
            }
            ReportSchemaPhase::SortedRows => register_sorted_rows(ports).await?,
            ReportSchemaPhase::Charts => register_static_indexes(ports, CHART_INDEXES).await?,
            ReportSchemaPhase::Bindings => ports.prepare_bindings().await?,
            ReportSchemaPhase::MetricRollups => {
                let keys = metric_rollups::INDEX_KEYS
                    .into_iter()
                    .map(|(key, direction)| (key.to_owned(), mongodb::bson::Bson::Int32(direction)))
                    .collect();
                ports
                    .register_index(
                        metric_rollups::COLLECTION,
                        report_index_model(keys, true, false),
                    )
                    .await?;
            }
            ReportSchemaPhase::AllocationRollups => ports.prepare_allocation_rollups().await?,
        }
    }
    Ok(())
}

// formal: core — Use the supplied fixed index keys and the proved option projection, stopping at the first MongoDB error. | crate::report_schema_rules::report_index_options
async fn register_static_indexes(
    ports: &impl ReportSchemaPorts,
    indexes: &[StaticIndex],
) -> Result<()> {
    for index in indexes {
        let keys = index
            .keys
            .iter()
            .map(|&(key, direction)| (key.to_owned(), mongodb::bson::Bson::Int32(direction)))
            .collect();
        ports
            .register_index(
                index.collection,
                report_index_model(keys, index.unique, false),
            )
            .await?;
    }
    Ok(())
}

// formal: core — Register both proved page directions for each sort, preserving the MongoDB keys and tie order. | crate::report_schema_rules::report_sort_pair
async fn register_sorted_rows(ports: &impl ReportSchemaPorts) -> Result<()> {
    for sort in Sort::ALL {
        let pair = report_sort_pair(sort.key());
        for direction in pair.directions {
            let mut keys = doc! {"report_id": 1};
            keys.insert(format!("nulls.{}", pair.sort), pair.presence_direction);
            keys.insert(format!("sorts.{}", pair.sort), direction);
            keys.insert("sandbox_id", direction);
            ports
                .register_index(ROWS, report_index_model(keys, false, false))
                .await?;
        }
    }
    Ok(())
}

// formal: core — Project the proved uniqueness and TTL into the MongoDB index model, preserving BSON key order. | crate::report_schema_rules::report_index_options
pub fn report_index_model(keys: Document, unique: bool, ttl: bool) -> IndexModel {
    let options = report_index_options(unique, ttl);
    IndexModel::builder()
        .keys(keys)
        .options(
            IndexOptions::builder()
                .unique(options.unique)
                .expire_after(options.expiry_seconds.map(Duration::from_secs))
                .build(),
        )
        .build()
}

// formal: core — Apply the proved insert-only control seed to each original key through the migration update port. | crate::report_schema_rules::report_control_seed
pub async fn seed_report_controls<Write>(
    write: impl Fn(Document, Document, bool, bool) -> Write,
) -> mongodb::error::Result<()>
where
    Write: Future<Output = mongodb::error::Result<()>>,
{
    for &key in CONTROL_KEYS {
        let seed = report_control_seed(key);
        write(
            doc! {"_id": seed.key},
            doc! {"$setOnInsert": {
                "document_schema_version": seed.version, "revision": seed.revision,
                "lease_until": seed.lease_until, "holder": seed.holder,
            }},
            seed.upsert,
            seed.multi,
        )
        .await?;
    }
    Ok(())
}
