use super::{attempt_with_outcome, dispatch, now_ms, run_batch, OutboxDependencies, CLAIM_LIMIT};
use crate::agent_manager::shard_router::ShardView;
use crate::outbox::{late_mint_patrol, metrics};
use crate::store::outbox_debts::WriterError;
use tokio::{sync::watch, time::Instant};

pub(in crate::outbox) async fn pass(
    deps: &OutboxDependencies,
    view: &ShardView,
    shutdown: &watch::Receiver<bool>,
    run_late_mint: bool,
    check_refills: bool,
    expiry_cursor: &mut Option<String>,
) -> Result<bool, WriterError> {
    let Some(scope) = view.work_scope() else {
        return Ok(false);
    };
    let bucket_is_current = |bucket| {
        !*shutdown.borrow()
            && shutdown.has_changed().is_ok()
            && deps
                .routing
                .snapshot(Instant::now())
                .is_some_and(|current| {
                    current.placement_revision() == scope.placement_revision
                        && current.my_assigned_buckets().binary_search(&bucket).is_ok()
                })
    };
    if check_refills {
        if let Err(error) = deps
            .store
            .activate_abandoned_refills(
                scope.buckets,
                scope.member_instance_id,
                bucket_is_current,
                CLAIM_LIMIT,
                now_ms(),
            )
            .await
        {
            tracing::warn!(%error, "Prepared refill guard recovery deferred");
        }
    }
    if run_late_mint {
        match deps
            .store
            .settle_expired_credentials(
                scope.buckets,
                bucket_is_current,
                expiry_cursor,
                CLAIM_LIMIT,
            )
            .await
        {
            Ok(0) => {}
            Ok(_) => deps.retirement_wake.notify_one(),
            Err(_) => tracing::warn!("Credential expiry patrol deferred"),
        }
    }
    let had_due = run_batch(&deps.store, scope.buckets, now_ms(), |row| async move {
        let is_current = || bucket_is_current(row.shard_id);
        let result = attempt_with_outcome(
            &deps.store,
            &row,
            scope.member_instance_id,
            &is_current,
            async |claim| {
                let expires_at_ms = claim.expires_at_ms;
                let claim_current = || is_current() && now_ms() < expires_at_ms;
                dispatch(deps, &row, claim, &claim_current).await
            },
            now_ms,
        )
        .await;
        match result {
            Ok(Some(elapsed)) => {
                metrics::settled(row.kind, elapsed);
                deps.retirement_wake.notify_one();
            }
            Err(_) => tracing::warn!(
                kind = row.kind.as_str(),
                "Outbox claim write failed and remains recoverable"
            ),
            Ok(None) => {}
        }
    })
    .await?;
    if run_late_mint {
        let member = scope.member_instance_id;
        late_mint_patrol::run_pass(deps, scope.buckets, member, &bucket_is_current, now_ms).await?;
    }
    Ok(had_due)
}
