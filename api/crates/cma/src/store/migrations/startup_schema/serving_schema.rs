//! Complete serving namespaces under the migration lease without changing the original schema receipt.
use super::*;
use crate::store::{
    agent_observation, allocation_buckets, native_cold_pool_retirements, released_runtimes, schema,
    usage_reports::{ReportingStore, CONTROL},
};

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
                    native_cold_pool_retirements::COLLECTION,
                    "agent_creation_provenance",
                ],
            )
            .await
            .map_err(|_| "declare serving namespaces")?;
            Ok(DECLARATION.with(|plan| std::mem::take(&mut *plan.lock().unwrap())))
        })
        .await
}

#[derive(Clone, Copy, Default)]
pub(super) struct Requirements {
    pub(super) allocation_buckets: bool,
    pub(super) shared_observation: bool,
    pub(super) runtime_release: bool,
    pub(super) cold_pool_retirement: bool,
}

impl Requirements {
    fn requires(self, collection: &str) -> bool {
        match collection {
            allocation_buckets::COLLECTION => self.allocation_buckets,
            agent_observation::COLLECTION => self.shared_observation,
            released_runtimes::COLLECTION | released_runtimes::TRANSITIONS_COLLECTION => {
                self.runtime_release
            }
            native_cold_pool_retirements::COLLECTION => self.cold_pool_retirement,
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
