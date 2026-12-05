use super::{document, model::Record, read, NativePreparedPlan};
use crate::store::contention::discover;
use crate::store::sandbox_mongo::{record_bson, MongoSandboxStore};
use futures_util::TryStreamExt;
use layer2_core::released_runtime::ReleasedLane;
use layer2_core::sandbox::{SandboxStoreError, WarmSandbox, WarmSandboxState};
use layer3_adapter::ReleasedRuntime;
use mongodb::bson::{doc, Bson, Document};

const MAX_TARGET: u8 = 2;
pub(super) const MAX_AGE_SECONDS: u64 = 1800;

fn target_document_id(machine: bool) -> &'static str {
    if machine {
        "machine-target"
    } else {
        "target"
    }
}

fn active_reservations_filter(machine: bool) -> Document {
    let channel = if machine {
        Bson::Boolean(true)
    } else {
        doc! {"$ne": true}.into()
    };
    doc! {
        "kind": "reservation",
        "machine": channel,
        "state": {"$in": ["preparing", "installing", "ready", "retiring"]},
    }
}

fn sort_by_id(records: &mut [Document]) {
    records.sort_by(|left, right| {
        left.get_str("_id")
            .unwrap_or_default()
            .cmp(right.get_str("_id").unwrap_or_default())
    });
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn reconcile_native_prepared_target(
        &self,
        desired: Option<&NativePreparedPlan>,
        target: u8,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        self.reconcile_native_prepared_class(desired, target, at, false)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn reconcile_native_prepared_class(
        &self,
        desired: Option<&NativePreparedPlan>,
        target: u8,
        at: &str,
        machine: bool,
    ) -> Result<(), SandboxStoreError> {
        let release = self.released_runtime();
        self.reconcile_native_prepared_release(desired, target, at, machine, &release)
            .await
    }

    #[cfg(test)]
    pub(crate) async fn reconcile_native_prepared_release(
        &self,
        desired: Option<&NativePreparedPlan>,
        target: u8,
        at: &str,
        machine: bool,
        release: &ReleasedRuntime,
    ) -> Result<(), SandboxStoreError> {
        self.reconcile_native_prepared_until(desired, target, at, machine, (release, None))
            .await
    }
}

enum PlanError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    Discovery(mongodb::error::Error),
    DiscoveryStopped,
}

enum PlanOutcome {
    Unchanged,
    Updated,
}
impl From<SandboxStoreError> for PlanError {
    fn from(e: SandboxStoreError) -> Self {
        Self::Domain(e)
    }
}
impl From<mongodb::error::Error> for PlanError {
    fn from(e: mongodb::error::Error) -> Self {
        Self::Driver(e)
    }
}

enum PlanDecision {
    Unchanged,
    Update {
        retiring: Vec<(layer2_core::SandboxId, Document)>,
        refill: usize,
    },
}

struct PlanSpec<'a> {
    desired: Option<&'a NativePreparedPlan>,
    plan_value: &'a Bson,
    target: u8,
    at: &'a str,
    machine: bool,
    release: &'a ReleasedRuntime,
}

fn evaluate_plan(
    previous: Option<&Document>,
    mut records: Vec<Document>,
    spec: &PlanSpec<'_>,
) -> Result<PlanDecision, SandboxStoreError> {
    let target_changed = previous.is_none_or(|previous| {
        previous.get_i32("target").ok() != Some(i32::from(spec.target))
            || previous.get("plan") != Some(spec.plan_value)
    });
    if previous.is_none()
        && spec.target == 0
        && spec.desired.is_none()
        && spec.machine
        && spec.release.machine.is_none()
    {
        return Ok(PlanDecision::Unchanged);
    }
    sort_by_id(&mut records);
    let occupied = records.len();
    let mut retained = 0usize;
    let mut retiring = Vec::new();
    let now = layer2_core::seconds_from_rfc3339(spec.at).ok_or(SandboxStoreError::Conflict)?;
    for old in records {
        let mut record = read(&old)?;
        if record.payload.state == WarmSandboxState::Retiring {
            continue;
        }
        let created = layer2_core::seconds_from_rfc3339(&record.payload.created_at)
            .ok_or(SandboxStoreError::Conflict)?;
        if spec.desired == Some(&record.plan)
            && retained < usize::from(spec.target)
            && now.saturating_sub(created) < MAX_AGE_SECONDS
        {
            retained += 1;
            continue;
        }
        record.payload.state = WarmSandboxState::Retiring;
        record.payload.revision = record
            .payload
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        record.payload.updated_at = spec.at.into();
        let mut next = document(&record)?;
        for key in ["lease_token", "lease_until"] {
            next.insert(key, old.get(key).cloned().unwrap_or(Bson::Null));
        }
        next.insert("check_after", spec.at);
        retiring.push((record.payload.id, next));
    }
    let refill = usize::from(spec.target)
        .saturating_sub(retained)
        .min(usize::from(MAX_TARGET).saturating_sub(occupied));
    if !target_changed && retiring.is_empty() && refill == 0 {
        return Ok(PlanDecision::Unchanged);
    }
    Ok(PlanDecision::Update { retiring, refill })
}

async fn plan(
    store: &MongoSandboxStore,
    desired: Option<&NativePreparedPlan>,
    target: u8,
    at: &str,
    machine: bool,
    (release, stop): (
        &ReleasedRuntime,
        Option<&tokio::sync::watch::Receiver<bool>>,
    ),
    session: &mut mongodb::ClientSession,
) -> Result<PlanOutcome, PlanError> {
    let target_filter = doc! {"_id": target_document_id(machine)};
    let plan_value = record_bson(&desired).map_err(SandboxStoreError::Corrupt)?;
    let query = store
        .native_prepared
        .find_one(target_filter.clone())
        .session(&mut *session);
    let previous = discover(stop, async { query.await })
        .await
        .ok_or(PlanError::DiscoveryStopped)?
        .map_err(PlanError::Discovery)?;
    if previous.is_none()
        && target == 0
        && desired.is_none()
        && machine
        && release.machine.is_none()
    {
        return Ok(PlanOutcome::Unchanged);
    }
    let records = discover(stop, async {
        let mut cursor = store
            .native_prepared
            .find(active_reservations_filter(machine))
            .session(&mut *session)
            .await?;
        cursor.stream(&mut *session).try_collect::<Vec<_>>().await
    })
    .await
    .ok_or(PlanError::DiscoveryStopped)?
    .map_err(PlanError::Discovery)?;
    if stop.is_some_and(|stop| *stop.borrow()) {
        return Err(PlanError::DiscoveryStopped);
    }
    let spec = PlanSpec {
        desired,
        plan_value: &plan_value,
        target,
        at,
        machine,
        release,
    };
    let PlanDecision::Update { retiring, refill } =
        evaluate_plan(previous.as_ref(), records, &spec)?
    else {
        return Ok(PlanOutcome::Unchanged);
    };
    if stop.is_some_and(|stop| *stop.borrow()) {
        return Err(PlanError::DiscoveryStopped);
    }
    // The class write serializes with ownership transfer. The lane write also
    // defeats an old planner whose class target still matches after promotion.
    let lane = if machine {
        ReleasedLane::Machine
    } else {
        ReleasedLane::Agent
    };
    store
        .fence_released_admission(release, lane, &mut *session)
        .await?;
    store
        .native_prepared
        .update_one(
            target_filter,
            doc! {
                "$inc": {"fence": 1_i64},
                "$set": {
                    "kind": "target", "target": i32::from(target), "plan": plan_value,
                    "document_schema_version": super::DOCUMENT_SCHEMA_VERSION,
                },
            },
        )
        .upsert(true)
        .session(&mut *session)
        .await?;
    for (id, next) in retiring {
        store
            .native_prepared
            .replace_one(doc! {"_id": id.as_str()}, next)
            .session(&mut *session)
            .await?;
    }
    if let Some(plan) = desired {
        for _ in 0..refill {
            let record = Record {
                plan: plan.clone(),
                payload: WarmSandbox::new(plan.warm_plan().clone(), at.into())?,
                ownership: None,
            };
            let mut value = document(&record)?;
            value.insert("lease_token", Bson::Null);
            value.insert("lease_until", at);
            value.insert("check_after", at);
            store
                .native_prepared
                .insert_one(value)
                .session(&mut *session)
                .await?;
        }
    }
    Ok(PlanOutcome::Updated)
}

#[cfg(test)]
#[path = "planning_tests.rs"]
mod planning_tests;
