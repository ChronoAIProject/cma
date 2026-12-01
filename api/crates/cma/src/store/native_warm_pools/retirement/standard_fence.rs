//! Transactionally fence the selected Standard policy plan before retiring a superseded target.
use super::*;
use crate::store::{
    commit_transaction, is_confirmed_body_retry, start_transaction,
    transaction_terminal::GuardedTerminal as _, CommitOutcome,
};
use mongodb::ClientSession;
use std::time::Duration;

const ATTEMPTS: usize = 5;

pub(super) enum BeginError {
    Driver(mongodb::error::Error),
    Authority(WarmPoolError),
}

impl From<mongodb::error::Error> for BeginError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

impl From<WarmPoolError> for BeginError {
    fn from(error: WarmPoolError) -> Self {
        Self::Authority(error)
    }
}

/// Proves a same-image Standard target belongs to an older, superseded
/// deployment policy or deployment-activated default size strictly below the
/// uniquely selected Standard plan. Operator-created custom sizes remain
/// protected across default-size changes.
pub(super) fn standard_policy_superseded(target: &PoolTarget, selected: &PoolTarget) -> bool {
    if target.machine || selected.machine || selected.retiring || selected.retired {
        return false;
    }
    let (Some(latest), Some(selected_at)) =
        (selected.activated_at, selected.agent_plan_activated_at)
    else {
        return false;
    };
    if target.id == selected.id
        || target.plan.spec.image.uri != selected.plan.spec.image.uri
        || target.plan.config_sha256 == selected.plan.config_sha256
    {
        return false;
    }
    let policy_changed = target.plan.spec.home != selected.plan.spec.home
        || target.plan.pod_policy != selected.plan.pod_policy;
    let default_size_changed = (target.activated_at.is_some()
        || target.agent_plan_activated_at.is_some())
        && (target.plan.spec.cpu_millis != selected.plan.spec.cpu_millis
            || target.plan.spec.memory_mib != selected.plan.spec.memory_mib);
    if !policy_changed && !default_size_changed {
        return false;
    }
    target.activated_at.is_none_or(|at| at <= latest)
        && target
            .agent_plan_activated_at
            .is_none_or(|at| at < selected_at)
}

fn agent_ambiguity_filter(store: &MongoNativeWarmPools, selected: &PoolTarget) -> Option<Document> {
    let at = selected.agent_plan_activated_at?;
    let mut scope = release_scope(store, false);
    scope.extend(doc! {
        "_id": {"$ne": &selected.id},
        "$or": [
            {
                "activated_at": selected.activated_at,
                "agent_plan_activated_at": at,
            },
            {
                "plan.spec.image.uri": &selected.plan.spec.image.uri,
                "activated_at": {"$type": "date"},
                "agent_plan_activated_at": {"$gte": at},
            },
        ],
    });
    Some(scope)
}

pub(in crate::store::native_warm_pools) async fn agent_selection_ambiguous(
    store: &MongoNativeWarmPools,
    selected: &PoolTarget,
) -> Result<bool, WarmPoolError> {
    let Some(scope) = agent_ambiguity_filter(store, selected) else {
        return Ok(true);
    };
    Ok(store
        .targets
        .find_one(scope)
        .await
        .map_err(|_| WarmPoolError::Unavailable)?
        .is_some())
}

async fn agent_selection_ambiguous_in(
    store: &MongoNativeWarmPools,
    selected: &PoolTarget,
    session: &mut ClientSession,
) -> Result<bool, BeginError> {
    let Some(scope) = agent_ambiguity_filter(store, selected) else {
        return Ok(true);
    };
    Ok(store
        .targets
        .find_one(scope)
        .session(&mut *session)
        .await?
        .is_some())
}

pub(in crate::store::native_warm_pools) async fn begin(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
) -> Result<PoolTarget, WarmPoolError> {
    if target.retiring {
        return Ok(target.clone());
    }
    if target.machine {
        let updated = store
            .targets
            .find_one_and_update(
                begin_target_filter(target)?,
                doc! {
                    "$set": {"retiring": true, "target_replicas": 0_i64},
                    "$inc": {"revision": 1_i64},
                },
            )
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        return updated.ok_or(WarmPoolError::Conflict).and_then(validate);
    }
    for attempt in 0..ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(1 << attempt)).await;
        }
        let mut session = store
            .database
            .client()
            .start_session()
            .await
            .map_err(|_| WarmPoolError::Unavailable)?;
        if let Err(error) = start_transaction(&mut session).await {
            if is_confirmed_body_retry(&error) {
                continue;
            }
            return Err(WarmPoolError::Unavailable);
        }
        let updated = match begin_standard_in(store, target, &mut session).await {
            Ok(updated) => updated,
            Err(error) => {
                if let Err(abort) = session.abort_guarded().await {
                    tracing::warn!(%abort, "Standard pool retirement abort was not acknowledged");
                }
                match error {
                    BeginError::Driver(error) if is_confirmed_body_retry(&error) => continue,
                    BeginError::Driver(error) => {
                        tracing::warn!(%error, "Standard pool retirement transaction failed");
                        return Err(WarmPoolError::Unavailable);
                    }
                    BeginError::Authority(error) => return Err(error),
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(updated),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Failed(error) => {
                tracing::warn!(%error, "Standard pool retirement commit failed");
                return Err(WarmPoolError::Unavailable);
            }
            CommitOutcome::Unknown(error) => {
                tracing::warn!(%error, "Standard pool retirement commit is uncertain; checking target");
                let observed = store.find(&target.id).await?.filter(|row| {
                    row.retiring
                        && row.target_replicas == 0
                        && row.revision == target.revision + 1
                        && row.plan == target.plan
                        && row.lease == target.lease
                });
                return observed.ok_or(WarmPoolError::Unavailable);
            }
        }
    }
    Err(WarmPoolError::Conflict)
}

pub(super) async fn begin_standard_in(
    store: &MongoNativeWarmPools,
    target: &PoolTarget,
    session: &mut ClientSession,
) -> Result<PoolTarget, BeginError> {
    store.fence_activation(false, session).await?;
    let mut scope = release_scope(store, false);
    scope.insert("activated_at", doc! {"$type": "date"});
    let latest_row = store
        .targets
        .find_one(scope)
        .sort(release_order(false))
        .session(&mut *session)
        .await?;
    match latest_row {
        None => {
            if target.activated_at.is_some() {
                return Err(WarmPoolError::Conflict.into());
            }
        }
        Some(selected) => {
            if selected.id == target.id || selected.retiring || selected.retired {
                return Err(WarmPoolError::Conflict.into());
            }
            let latest = selected.activated_at.ok_or(WarmPoolError::Conflict)?;
            let mut conflict = release_scope(store, false);
            conflict.insert("activated_at", latest);
            conflict.insert(
                "plan.spec.image.uri",
                doc! {"$ne": &selected.plan.spec.image.uri},
            );
            if store
                .targets
                .find_one(conflict)
                .session(&mut *session)
                .await?
                .is_some()
            {
                return Err(WarmPoolError::Conflict.into());
            }
            let mut selected_filter = release_scope(store, false);
            selected_filter.extend(doc! {
                "_id": &selected.id,
                "activated_at": latest,
                "plan.spec.image.uri": &selected.plan.spec.image.uri,
                "retiring": {"$ne": true},
                "retired": {"$ne": true},
            });
            if selected.plan.spec.image.uri == target.plan.spec.image.uri {
                if !standard_policy_superseded(target, &selected)
                    || agent_selection_ambiguous_in(store, &selected, session).await?
                {
                    return Err(WarmPoolError::Conflict.into());
                }
                let selected_at = selected
                    .agent_plan_activated_at
                    .ok_or(WarmPoolError::Conflict)?;
                selected_filter.insert("agent_plan_activated_at", selected_at);
                selected_filter.insert("plan.config_sha256", &selected.plan.config_sha256);
            } else if target.activated_at.is_some_and(|at| at >= latest)
                || (selected.agent_plan_activated_at.is_some()
                    && agent_selection_ambiguous_in(store, &selected, session).await?)
            {
                return Err(WarmPoolError::Conflict.into());
            }
            // Contend on the selected target document inside this same
            // transaction so racing Managers cannot retire both pools.
            let fenced = store
                .targets
                .update_one(selected_filter, doc! {"$inc": {"retirement_guard": 1_i64}})
                .session(&mut *session)
                .await?;
            if fenced.matched_count != 1 {
                return Err(WarmPoolError::Conflict.into());
            }
        }
    }
    let updated = store
        .targets
        .find_one_and_update(
            begin_target_filter(target)?,
            doc! {
                "$set": {"retiring": true, "target_replicas": 0_i64},
                "$inc": {"revision": 1_i64},
            },
        )
        .return_document(ReturnDocument::After)
        .session(&mut *session)
        .await?;
    Ok(updated.ok_or(WarmPoolError::Conflict).and_then(validate)?)
}

fn begin_target_filter(target: &PoolTarget) -> Result<Document, WarmPoolError> {
    let mut filter = fence(target);
    filter.insert("preparation", doc! {"$exists": false});
    filter.insert("retiring", doc! {"$ne": true});
    filter.insert(
        "activated_at",
        mongodb::bson::serialize_to_bson(&target.activated_at)
            .map_err(|_| WarmPoolError::Unavailable)?,
    );
    filter.insert(
        "agent_plan_activated_at",
        mongodb::bson::serialize_to_bson(&target.agent_plan_activated_at)
            .map_err(|_| WarmPoolError::Unavailable)?,
    );
    filter.insert(
        "machine_plan_activated_at",
        mongodb::bson::serialize_to_bson(&target.machine_plan_activated_at)
            .map_err(|_| WarmPoolError::Unavailable)?,
    );
    Ok(filter)
}
