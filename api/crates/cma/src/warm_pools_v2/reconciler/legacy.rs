//! Drain historical operator definitions once the serving pool is unambiguous.
use super::{
    LaneRelease, PoolStep, PoolTargetReconciler, PoolTargetRecord, WarmPoolStatus, WarmPoolV2Error,
};

impl PoolTargetReconciler {
    pub(super) async fn reconcile_legacy(
        &self,
        record: &PoolTargetRecord,
        lanes: &[LaneRelease],
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let lane = lanes.iter().find(|lane| lane.lane == record.target.lane());
        let authoritative = match lane.and_then(|lane| lane.active_default_pool_id.as_deref()) {
            Some(id) => self.store.pool_target(id).await?,
            None => None,
        };
        if record.target.target_replicas == 0
            || authoritative.is_some_and(|selected| {
                selected.target.target_replicas > 0
                    || selected.configuration.spec.image.uri != record.configuration.spec.image.uri
            })
        {
            return self
                .advance(
                    record,
                    WarmPoolStatus::Draining,
                    Some(now_ms),
                    now_ms,
                    PoolStep::Draining,
                    None,
                )
                .await;
        }
        Ok(PoolStep::Steady)
    }
}
