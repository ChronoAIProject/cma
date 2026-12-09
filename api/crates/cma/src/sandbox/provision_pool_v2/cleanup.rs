use super::{now_ms, ProvisionPoolV2Deps};
use crate::warm_pools_v2::metrics::timed_txn;

pub(super) async fn activate_abort_cleanup(
    deps: &ProvisionPoolV2Deps,
    debt_key: &str,
    sandbox_id: &str,
    last_known_sandbox_name: Option<&str>,
) {
    let activate = deps.store.tx_activate_pool_claim_cleanup_on_abort(
        debt_key,
        last_known_sandbox_name,
        now_ms(),
    );
    match timed_txn("activate_cleanup", activate).await {
        Ok(_) => deps.wake.outbox_committed(sandbox_id),
        Err(error) => tracing::warn!(
            debt_key,
            sandbox_id,
            %error,
            "failed to activate PoolClaimCleanup on abort; recovery sweep will reconcile"
        ),
    }
}
