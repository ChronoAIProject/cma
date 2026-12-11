use super::{
    needs_converge, LaneRelease, PoolObservation, PoolOpKind, PoolStep, PoolTargetReconciler,
    PoolTargetRecord, WarmPoolMode, WarmPoolStatus, WarmPoolV2Error,
};

impl PoolTargetReconciler {
    pub(super) async fn prepare(
        &self,
        record: &PoolTargetRecord,
        observation: Option<PoolObservation>,
        lanes: &[LaneRelease],
        member: &str,
        now_ms: i64,
    ) -> Result<PoolStep, WarmPoolV2Error> {
        let target = &record.target;
        // Pass 1 already persisted durable provider bindings with no pending reconcile or lease;
        // wait for the K8s Watch to project the freshly created Template/Pool rather than firing
        // a redundant Pass 2 converge that races the Watch and risks duplicate POST 409s.
        if observation.is_none()
            && record.binding.is_some()
            && !record.reconcile_requested
            && target.op_lease.is_none()
        {
            return Ok(PoolStep::Steady);
        }
        if needs_converge(record, observation, target.target_replicas) {
            let kind = if target.mode == WarmPoolMode::OnDemandCold {
                PoolOpKind::EnsureColdPool
            } else {
                PoolOpKind::PrepareCandidate
            };
            return Ok(self
                .converge(record, false, kind, member, now_ms)
                .await?
                .into());
        }
        let Some(observed) = observation.filter(|o| o.observed && !o.deleting) else {
            return Ok(PoolStep::Steady);
        };
        let expected_selected = if target.mode == WarmPoolMode::LaneDefault {
            let Some(lane) = lanes.iter().find(|lane| lane.lane == target.lane()) else {
                return Ok(PoolStep::Steady);
            };
            let id = target.pool_id.as_str();
            if lane
                .candidate
                .as_ref()
                .is_some_and(|candidate| candidate.pool_id == id)
            {
                return Ok(PoolStep::Steady);
            }
            let selected = lane.active_default_pool_id.as_deref() == Some(id);
            let disabled = target.operator_replicas == Some(0)
                && target.target_replicas == 0
                && observed.ready_replicas == 0
                && observed.matches_binding
                && selected;
            if !selected && !disabled {
                return Ok(PoolStep::Steady);
            }
            Some(selected)
        } else {
            None
        };
        self.advance(
            record,
            WarmPoolStatus::Active,
            None,
            now_ms,
            PoolStep::Activated,
            expected_selected,
        )
        .await
    }
}
