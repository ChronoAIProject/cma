//! Spread low-credit checkpoints across the minute using retained payer standing.

use super::{
    authority_projection, read_checkpoint_authority, unavailable, MongoSandboxStore,
    UsageCheckpointAuthority,
};
use cma_usage::sandbox_usage::minute_checkpoint::{paced_cutoff, CHECKPOINT_SECONDS};
use futures_util::{stream, StreamExt, TryStreamExt};
use layer2_core::{sandbox::lifecycle::SandboxStatus, sandbox::store::SandboxStoreError};
use mongodb::bson::doc;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::sync::watch;

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}

const SANDBOX_PAGE: usize = 100;
const CHECKPOINTS_PER_TICK: usize = 24;
const MEMBERSHIP_REFRESH: Duration = Duration::from_secs(10);

/// A typed adapter over the durable Usage standing store. It performs no provider call.
#[async_trait::async_trait]
pub(crate) trait LowCheckpointOwners: Send + Sync {
    async fn page(&self, after: &str) -> Result<LowCheckpointPage, SandboxStoreError>;
}

pub(crate) struct LowCheckpointOwner {
    pub(crate) payer: String,
    pub(crate) valid_until_ms: u64,
}

pub(crate) struct LowCheckpointPage {
    pub(crate) owners: Vec<LowCheckpointOwner>,
    pub(crate) next_after: Option<String>,
}

#[derive(Default)]
pub(crate) struct LowCheckpointSchedule {
    pub(super) owners: BTreeMap<String, u64>,
    targets: BTreeMap<String, UsageCheckpointAuthority>,
}

impl MongoSandboxStore {
    pub(crate) fn spawn_paced_checkpoint_membership(
        self: &Arc<Self>,
        source: Arc<dyn LowCheckpointOwners>,
        mut stop: watch::Receiver<bool>,
        schedule: watch::Sender<LowCheckpointSchedule>,
    ) -> tokio::task::JoinHandle<()> {
        let store = Arc::clone(self);
        tokio::spawn(async move {
            let mut refresh = tokio::time::interval(MEMBERSHIP_REFRESH);
            refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = refresh.tick() => {
                        tokio::select! {
                            _ = stop.changed() => break,
                            result = store.paced_checkpoint_schedule(source.as_ref()) => {
                                match result {
                                    Ok(snapshot) => { schedule.send_replace(snapshot); }
                                    Err(error) => tracing::warn!(%error, "could not refresh paced usage schedule"),
                                }
                            }
                        }
                    }
                }
            }
        })
    }

    pub(crate) fn spawn_paced_usage_meter(
        self: &Arc<Self>,
        mut stop: watch::Receiver<bool>,
        schedule: watch::Receiver<LowCheckpointSchedule>,
    ) -> tokio::task::JoinHandle<()> {
        let store = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut attempted = BTreeMap::new();
            loop {
                tokio::select! {
                    _ = stop.changed() => break,
                    _ = tick.tick() => {
                        let now_ms = epoch_millis();
                        let due = schedule.borrow().due(now_ms / 1_000, now_ms, &mut attempted);
                        tokio::select! {
                            _ = stop.changed() => break,
                            _ = store.record_paced_usage(due, &mut attempted) => {}
                        }
                    }
                }
            }
        })
    }

    async fn paced_checkpoint_schedule(
        &self,
        source: &dyn LowCheckpointOwners,
    ) -> Result<LowCheckpointSchedule, SandboxStoreError> {
        let mut snapshot = LowCheckpointSchedule::default();
        let mut after = String::new();
        loop {
            let page = source.page(&after).await?;
            for owner in page.owners {
                self.paced_checkpoint_targets(&owner.payer, &mut snapshot.targets)
                    .await?;
                snapshot.owners.insert(owner.payer, owner.valid_until_ms);
            }
            let Some(next) = page.next_after else {
                return Ok(snapshot);
            };
            if next <= after {
                return Err(SandboxStoreError::Corrupt(
                    "invalid paced owner cursor".into(),
                ));
            }
            after = next;
        }
    }

    async fn paced_checkpoint_targets(
        &self,
        payer: &str,
        targets: &mut BTreeMap<String, UsageCheckpointAuthority>,
    ) -> Result<(), SandboxStoreError> {
        let mut after = String::new();
        loop {
            let mut cursor = self
                .sandboxes
                .find(doc! {
                    "owner": payer,
                    "status": SandboxStatus::Active.as_str(),
                    "_id": {"$gt": &after},
                })
                .projection(authority_projection())
                .sort(doc! {"_id": 1})
                .limit(SANDBOX_PAGE as i64)
                .await
                .map_err(unavailable)?;
            let mut count = 0;
            while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
                let target = read_checkpoint_authority(&row)?;
                after.clone_from(&target.sandbox_id);
                targets.insert(target.sandbox_id.clone(), target);
                count += 1;
            }
            if count < SANDBOX_PAGE {
                return Ok(());
            }
        }
    }

    async fn record_paced_usage(
        &self,
        due: Vec<(UsageCheckpointAuthority, u64)>,
        attempted: &mut BTreeMap<String, u64>,
    ) {
        let mut results = stream::iter(due)
            .map(|(target, cutoff)| async move {
                let result = self
                    .checkpoint_usage_minute(&target.sandbox_id, cutoff, &target)
                    .await;
                (target.sandbox_id, cutoff, result)
            })
            .buffer_unordered(CHECKPOINTS_PER_TICK);
        while let Some((id, cutoff, result)) = results.next().await {
            match result {
                Ok(
                    super::UsageCheckpointOutcome::Recorded(_)
                    | super::UsageCheckpointOutcome::Unchanged,
                ) => {
                    attempted.insert(id, cutoff);
                }
                Ok(super::UsageCheckpointOutcome::Superseded) => {}
                Err(error) => tracing::warn!(%error, "paced usage checkpoint remains pending"),
            }
        }
    }
}

impl LowCheckpointSchedule {
    // formal: no decision — Copy the recorded expiry for the exact payer key.
    pub(super) fn owner_expiry(&self, payer: &str) -> Option<u64> {
        self.owners.get(payer).copied()
    }

    fn covers(&self, payer: &str, now_ms: u64) -> bool {
        self.owner_expiry(payer)
            .is_some_and(|expires| now_ms < expires)
    }

    #[cfg(test)]
    pub(crate) fn with_owner_for_test(payer: String, expiry_ms: u64) -> Self {
        let mut schedule = Self::default();
        schedule.owners.insert(payer, expiry_ms);
        schedule
    }

    fn due(
        &self,
        now: u64,
        now_ms: u64,
        attempted: &mut BTreeMap<String, u64>,
    ) -> Vec<(UsageCheckpointAuthority, u64)> {
        attempted.retain(|id, _| self.targets.contains_key(id));
        let mut due: Vec<_> = self
            .targets
            .iter()
            .filter_map(|(id, target)| {
                if !self.covers(&target.owner, now_ms) {
                    return None;
                }
                let phase = u64::from(Sha256::digest(id.as_bytes())[0]) % CHECKPOINT_SECONDS;
                let cutoff = paced_cutoff(now, phase)?;
                if attempted.get(id).is_some_and(|last| *last >= cutoff) {
                    return None;
                }
                Some((cutoff, phase, target))
            })
            .collect();
        due.sort_unstable_by(
            |(left_cutoff, left_phase, left), (right_cutoff, right_phase, right)| {
                (left_cutoff, left_phase, &left.sandbox_id).cmp(&(
                    right_cutoff,
                    right_phase,
                    &right.sandbox_id,
                ))
            },
        );
        due.into_iter()
            .take(CHECKPOINTS_PER_TICK)
            .map(|(cutoff, _, target)| (target.clone(), cutoff))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paced_tick_bounds_catch_up_and_excludes_expired_owner() {
        let mut schedule = LowCheckpointSchedule::default();
        schedule.owners.insert("owner-fixture".into(), 120_001);
        for ordinal in 0..(CHECKPOINTS_PER_TICK + 3) {
            let sandbox_id = format!("sandbox-fixture-{ordinal:03}");
            schedule.targets.insert(
                sandbox_id.clone(),
                UsageCheckpointAuthority {
                    sandbox_id,
                    owner: "owner-fixture".into(),
                    created_at: "1970-01-01T00:00:01Z".into(),
                    retired: false,
                    generation: Some(1),
                    operation: None,
                },
            );
        }
        let mut attempted = BTreeMap::new();
        let first = schedule.due(119, 119_000, &mut attempted);
        assert_eq!(first.len(), CHECKPOINTS_PER_TICK);
        assert!(first.iter().all(|(_, cutoff)| *cutoff == 60));
        for (target, cutoff) in first {
            attempted.insert(target.sandbox_id, cutoff);
        }
        let next = schedule.due(119, 119_999, &mut attempted);
        assert_eq!(next.len(), 3);
        assert!(next
            .iter()
            .all(|(target, cutoff)| *cutoff == 60 && !attempted.contains_key(&target.sandbox_id)));
        let after_boundary = schedule.due(120, 120_000, &mut attempted);
        assert_eq!(
            after_boundary
                .iter()
                .take(3)
                .map(|(target, cutoff)| (&target.sandbox_id, cutoff))
                .collect::<Vec<_>>(),
            next.iter()
                .map(|(target, cutoff)| (&target.sandbox_id, cutoff))
                .collect::<Vec<_>>()
        );
        assert!(schedule.due(120, 120_001, &mut attempted).is_empty());
    }
}
