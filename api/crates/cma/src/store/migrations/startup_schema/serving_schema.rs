//! Complete serving namespaces under the migration lease without changing the original schema receipt.
use super::*;
use crate::store::{
    account_deletions, agent_lifecycle_operations, agent_observation, allocation_buckets,
    legacy_schema::NATIVE_COLD_POOL_RETIREMENTS,
    released_runtimes, schema,
    usage_reports::{ReportingStore, CONTROL},
};
use cma_service_migrations::warm_pool_v2::WARM_POOL_TARGETS_V2;
use mongodb::options::IndexOptions;

const MEMBER_CLAIM_INDEX: &str = "agent_lifecycle_member_claim";

pub(super) async fn load(db: &Database) -> Result<Plan> {
    DECLARATION
        .scope(Mutex::new(Plan::default()), async {
            ReportingStore::prepare_schema(db)
                .await
                .map_err(|_| "declare reporting schema")?;
            ReportingStore::prepare_allocation_bucket_schema(db)
                .await
                .map_err(|_| "declare allocation bucket schema")?;
            schema::ensure_collections(
                db,
                &[
                    agent_observation::COLLECTION,
                    released_runtimes::COLLECTION,
                    released_runtimes::TRANSITIONS_COLLECTION,
                    NATIVE_COLD_POOL_RETIREMENTS,
                    "agent_creation_provenance",
                ],
            )
            .await
            .map_err(|_| "declare serving namespaces")?;
            for (name, indexes) in cma_notifications::store::notification_indexes() {
                schema::ensure_collections(db, &[name]).await
                    .map_err(|_| "declare notification collection")?;
                if !indexes.is_empty() {
                    schema::startup_indexes(&db.collection::<Document>(name), indexes)
                        .await.map_err(|_| "declare notification indexes")?;
                }
            }
            // The v1 manifest hashes its catalog. Build this index through
            // serving preparation so existing v1 receipts remain valid.
            schema::startup_indexes(
                &db.collection::<Document>(agent_lifecycle_operations::COLLECTION),
                [IndexModel::builder()
                    .keys(
                        doc! { "op_lease.holder": 1, "status": 1, "shard_id": 1, "created_at": 1 },
                    )
                    .options(
                        IndexOptions::builder()
                            .name(MEMBER_CLAIM_INDEX.to_owned())
                            .partial_filter_expression(doc! { "op_lease.member_bound": true })
                            .build(),
                    )
                    .build()],
            )
            .await
            .map_err(|_| "declare Agent lifecycle member claim index")?;
            schema::startup_indexes(
                &db.collection::<Document>(crate::store::sandbox_mongo::AGENT_COMMANDS),
                [crate::store::agent_commands::pending_interrupt_index()],
            )
            .await
            .map_err(|_| "declare pending Agent interrupt index")?;
            account_deletions::prepare_admission_indexes(db)
                .await
                .map_err(|_| "declare account deletion admission indexes")?;
            schema::startup_indexes(
                &db.collection::<Document>(account_deletions::DRAIN_EVIDENCE),
                [IndexModel::builder()
                    .keys(doc! { "published": 1 })
                    .options(
                        IndexOptions::builder()
                            .name("account_erasure_drain_evidence_unpublished".to_owned())
                            .partial_filter_expression(doc! { "published": false })
                            .build(),
                    )
                    .build()],
            )
            .await
            .map_err(|_| "declare account erasure drain evidence index")?;
            schema::startup_indexes(
                &db.collection::<Document>(WARM_POOL_TARGETS_V2),
                [
                    IndexModel::builder()
                        .keys(doc! { "status": 1, "lane_machine": 1, "release_seq": -1, "_id": 1 })
                        .options(
                            IndexOptions::builder()
                                .name("warm_pool_targets_v2_non_retired_admin".to_owned())
                                .partial_filter_expression(doc! {
                                    "status": { "$in": ["preparing", "active", "draining", "removing"] },
                                })
                                .build(),
                        )
                        .build(),
                    IndexModel::builder()
                        .keys(doc! { "lane_machine": 1, "release_seq": -1, "_id": 1 })
                        .options(
                            IndexOptions::builder()
                                .name("warm_pool_targets_v2_admin_sort".to_owned())
                                .build(),
                        )
                        .build(),
                    IndexModel::builder()
                        .keys(doc! { "image": 1, "status": 1 })
                        .options(
                            IndexOptions::builder()
                                .name("warm_pool_targets_v2_image_status".to_owned())
                                .build(),
                        )
                        .build(),
                ],
            )
            .await
            .map_err(|_| "declare warm pool v2 query indexes")?;
            Ok(DECLARATION.with(|plan| std::mem::take(&mut *plan.lock().unwrap())))
        })
        .await
}

#[cfg(test)]
pub(super) fn omit_member_claim_for_predecessor(plan: &mut Plan) {
    let models = plan
        .indexes
        .get_mut(agent_lifecycle_operations::COLLECTION)
        .unwrap();
    let before = models.len();
    models.retain(|model| {
        model
            .options
            .as_ref()
            .and_then(|options| options.name.as_deref())
            != Some(MEMBER_CLAIM_INDEX)
    });
    assert_eq!(before - models.len(), 1);
}

#[derive(Clone, Copy, Default)]
pub(super) struct Requirements {
    pub(super) allocation_buckets: bool,
    pub(super) shared_observation: bool,
    pub(super) runtime_release: bool,
    pub(super) cold_pool_retirement: bool,
    pub(super) warm_pool_v2: bool,
    pub(super) account_deletion: bool,
    pub(super) notifications: bool,
}

impl Requirements {
    fn requires(self, collection: &str) -> bool {
        let notices = cma_notifications::rules::notification_schema();
        let state = cma_notifications::rules::notification_state_schema();
        if [
            notices.items,
            notices.commands,
            state.read_state,
            state.receipts,
        ]
        .contains(&collection)
        {
            return self.notifications;
        }
        match collection {
            allocation_buckets::COLLECTION => self.allocation_buckets,
            agent_observation::COLLECTION => self.shared_observation,
            released_runtimes::COLLECTION | released_runtimes::TRANSITIONS_COLLECTION => {
                self.runtime_release
            }
            NATIVE_COLD_POOL_RETIREMENTS => self.cold_pool_retirement,
            WARM_POOL_TARGETS_V2 => self.warm_pool_v2,
            account_deletions::RECORDS
            | account_deletions::EVENTS
            | account_deletions::DRAIN_EVIDENCE => self.account_deletion,
            _ => true,
        }
    }
}

pub(super) async fn inspect(
    db: &Database,
    plan: &Plan,
    requirements: Requirements,
) -> Result<bool> {
    if !plan
        .catalog_present(db, |name| requirements.requires(name))
        .await?
    {
        return Ok(false);
    }
    if !controls_present(db, ReportingStore::CONTROL_KEYS, false).await? {
        return Ok(false);
    }
    let lanes = ReportingStore::allocation_control_keys();
    Ok(!requirements.allocation_buckets || controls_present(db, &lanes, true).await?)
}

async fn controls_present(db: &Database, keys: &[&str], lanes: bool) -> Result<bool> {
    use futures_util::TryStreamExt;

    let rows = db
        .collection::<Document>(CONTROL)
        .find(doc! {"_id":{"$in":keys}})
        .hint(mongodb::options::Hint::Name("_id_".into()))
        .read_concern(ReadConcern::majority())
        .max_time(IO)
        .await
        .map_err(startup_io)?
        .try_collect::<Vec<_>>()
        .await
        .map_err(startup_io)?;
    if !rows.iter().all(|row| valid_control(row, lanes)) {
        return Err("Reporting control row is invalid");
    }
    Ok(rows.len() == keys.len())
}

fn valid_control(row: &Document, lane: bool) -> bool {
    row.get_i64("document_schema_version").ok() == Some(1)
        && row.get_str("holder").is_ok()
        && if lane {
            row.get_i64("generation").is_ok_and(|value| value >= 0)
                && row.get_datetime("lease_until").is_ok()
                && row.get_datetime("next_at").is_ok()
        } else {
            row.get_i64("revision").is_ok_and(|value| value >= 0)
                && row.get_i64("lease_until").is_ok_and(|value| value >= 0)
        }
}

pub(super) async fn apply(db: &Database, plan: &Plan, requirements: Requirements) -> Result<()> {
    plan.apply_catalog(db, |name| requirements.requires(name))
        .await?;
    ReportingStore::seed_controls(db)
        .await
        .map_err(startup_io)?;
    if requirements.allocation_buckets {
        ReportingStore::seed_allocation_bucket_controls(db)
            .await
            .map_err(startup_io)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::{Bson, DateTime};

    #[test]
    fn reporting_control_validation_preserves_live_leases_and_rejects_drift() {
        let reporting = doc! {
            "document_schema_version": 1_i64, "holder": "fixture",
            "revision": 12_i64, "lease_until": 140_i64,
        };
        let lane = doc! {
            "document_schema_version": 1_i64, "holder": "fixture",
            "generation": 9_i64, "lease_until": DateTime::from_millis(1_100),
            "next_at": DateTime::from_millis(2_200),
            "record": {"day": 0_i64, "cutoff": 3_600_i64, "after": Bson::Null, "pass_complete": false},
        };
        assert!(valid_control(&reporting, false));
        assert!(valid_control(&lane, true));
        assert!(!valid_control(&lane, false));
        assert!(!valid_control(&reporting, true));
        let mut wrong_version = lane.clone();
        wrong_version.insert("document_schema_version", 2_i64);
        assert!(!valid_control(&wrong_version, true));
        let mut missing_deadline = lane;
        missing_deadline.remove("next_at");
        assert!(!valid_control(&missing_deadline, true));
        let mut invalid_holder = reporting;
        invalid_holder.insert("holder", 42_i64);
        assert!(!valid_control(&invalid_holder, false));
    }
}
