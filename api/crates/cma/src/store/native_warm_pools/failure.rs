use super::*;

pub(super) const DEFAULT_RECONCILE_INTERVAL_MS: i64 = 15_000;
/// Already-drained retiring pools have zero spare capacity and are only
/// waiting for retained Sandboxes to upgrade or retire before deleting their
/// definitions. Recheck every 5 minutes instead of re-scanning every 15s.
pub(super) const DRAINED_RETIREMENT_RECHECK_MS: i64 = 300_000;

pub(super) fn reconcile_interval_ms(target: &PoolTarget, failure: Option<PoolFailure>) -> i64 {
    if failure.is_none()
        && target.retiring
        && target.applied_revision == target.revision
        && target.error.is_none()
    {
        DRAINED_RETIREMENT_RECHECK_MS
    } else {
        DEFAULT_RECONCILE_INTERVAL_MS
    }
}

fn failure_document(failure: PoolFailure, observed: i64, retry: i64) -> Document {
    let mut document = doc! {
        "phase": failure.phase,
        "reason": failure.reason,
        "observed_at_ms": observed,
        "retry_after_ms": retry,
    };
    if let Some(subreason) = failure.subreason {
        document.insert("subreason", subreason);
    }
    document
}

impl MongoNativeWarmPools {
    pub(super) async fn finish_attempt(
        &self,
        target: &PoolTarget,
        failure: Option<PoolFailure>,
    ) -> Result<(), WarmPoolError> {
        let observed = DateTime::now().timestamp_millis();
        let retry = observed + reconcile_interval_ms(target, failure);
        let mut fields = doc! {
            "lease": mongodb::bson::Bson::Null,
            "lease_until": DateTime::from_millis(0),
            "reconcile_after": DateTime::from_millis(retry),
            "error": failure.map_or(mongodb::bson::Bson::Null, |failure| failure.message.into()),
            "reconciliation_failure": failure.map_or(mongodb::bson::Bson::Null, |failure| {
                failure_document(failure, observed, retry).into()
            }),
        };
        let mut update = doc! {};
        if failure.is_none() {
            fields.insert("applied_revision", target.revision);
            update.insert(
                "$unset",
                doc! {"preparation.pending_revision": "", "preparation.effect_until": "", "operator_resize": ""},
            );
        }
        update.insert("$set", fields);
        self.check_fenced_write(self.targets.update_one(fence(target), update).await)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn already_drained_retiring_pool_backs_off_while_active_and_pending_retry_promptly() {
        let mut target = crate::warm_pools::tests::target();
        target.revision = 2;
        target.applied_revision = 2;
        target.error = None;

        // Active (non-retiring) pool keeps 15s periodic reconciliation.
        target.retiring = false;
        assert_eq!(
            reconcile_interval_ms(&target, None),
            DEFAULT_RECONCILE_INTERVAL_MS
        );

        // First drain confirmation (`applied_revision < revision`) keeps 15s so
        // empty definitions are removed promptly on the next pass.
        target.retiring = true;
        target.target_replicas = 0;
        target.applied_revision = 1;
        assert_eq!(
            reconcile_interval_ms(&target, None),
            DEFAULT_RECONCILE_INTERVAL_MS
        );

        // Once already drained cleanly (`applied_revision == revision && error.is_none()`),
        // back off to 5 minutes so drained pools do not scan sandboxes every 15s forever.
        target.applied_revision = 2;
        assert_eq!(
            reconcile_interval_ms(&target, None),
            DRAINED_RETIREMENT_RECHECK_MS
        );

        // Recovery from a prior error keeps one prompt 15s confirmation before backing off.
        target.error = Some("transient error".into());
        assert_eq!(
            reconcile_interval_ms(&target, None),
            DEFAULT_RECONCILE_INTERVAL_MS
        );
        target.error = None;

        // Any failure (including pending drain or foreground deletion) retries in 15s.
        let pending = PoolFailure::retirement("spare_drain_pending", "waiting for drain");
        assert_eq!(
            reconcile_interval_ms(&target, Some(pending)),
            DEFAULT_RECONCILE_INTERVAL_MS
        );
    }

    #[test]
    fn failure_document_persists_subreason_only_when_present() {
        let plain = PoolFailure::retirement("spare_drain_pending", "waiting for drain");
        let plain_doc = failure_document(plain, 100, 15_100);
        assert!(!plain_doc.contains_key("subreason"));
        let decoded_plain: layer1_public::rest::admin::warm_pools::WarmPoolFailure =
            mongodb::bson::deserialize_from_document(plain_doc).unwrap();
        assert_eq!(decoded_plain.reason, "spare_drain_pending");
        assert_eq!(decoded_plain.subreason, None);

        let detailed = PoolFailure::retirement_with_subreason(
            "sandbox_unsettled",
            "missing_claim",
            "waiting for claim",
        );
        let detailed_doc = failure_document(detailed, 200, 15_200);
        assert_eq!(detailed_doc.get_str("reason").unwrap(), "sandbox_unsettled");
        assert_eq!(detailed_doc.get_str("subreason").unwrap(), "missing_claim");
        let decoded_detailed: layer1_public::rest::admin::warm_pools::WarmPoolFailure =
            mongodb::bson::deserialize_from_document(detailed_doc).unwrap();
        assert_eq!(decoded_detailed.reason, "sandbox_unsettled");
        assert_eq!(decoded_detailed.subreason.as_deref(), Some("missing_claim"));
    }
}
