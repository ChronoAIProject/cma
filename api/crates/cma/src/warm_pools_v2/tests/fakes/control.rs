use super::{
    binding, FakeControl, NativePoolBinding, PoolControlError, PoolReconcile, PoolReconcileTrace,
    ProviderWrite,
};
use layer3_adapter::agent_sandbox::PoolWriteDecision;

impl FakeControl {
    /// One provider reconcile, decided and applied without holding.
    pub(super) fn apply(
        &self,
        request: &PoolReconcile,
        trace: &mut PoolReconcileTrace,
    ) -> Result<NativePoolBinding, PoolControlError> {
        let mut state = self.state();
        state.reconciles += 1;
        if let Some(reason) = state.unavailable.clone() {
            return Err(PoolControlError::Unavailable(reason));
        }
        if let Some(observed_fence) = state
            .pools
            .get(&request.pool_id)
            .map(|pool| pool.op_fence)
            .filter(|fence| *fence > request.op_fence)
        {
            trace.pool = Some(PoolWriteDecision::RefusedStaleFence {
                pool_uid: None,
                held_fence: request.op_fence,
                observed_fence,
            });
            return Err(PoolControlError::Superseded);
        }
        if let Some(create) = state.unanswered {
            trace.writes_attempted.push(create);
            trace.creates_unanswered.push(create);
            return Err(PoolControlError::Unavailable("create unanswered".into()));
        }
        // An absent pool is created with its template; an existing one is patched.
        if state.pools.contains_key(&request.pool_id) {
            trace.writes_attempted.push(ProviderWrite::PoolPatch);
        } else {
            if !state.templates.contains(&request.pool_id) {
                trace.writes_attempted.push(ProviderWrite::TemplateCreate);
            }
            trace.writes_attempted.push(ProviderWrite::PoolCreate);
        }
        trace.pool = Some(PoolWriteDecision::Written { pool_uid: None });
        let pool = state.pools.entry(request.pool_id.clone()).or_default();
        pool.desired = request.target_replicas;
        pool.ready = pool.ready.min(request.target_replicas);
        pool.op_fence = request.op_fence;
        let applied = binding(&request.configuration);
        pool.binding = Some(applied.clone());
        state.templates.insert(request.pool_id.clone());
        Ok(applied)
    }
}
