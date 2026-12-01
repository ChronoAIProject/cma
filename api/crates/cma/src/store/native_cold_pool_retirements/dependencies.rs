//! Conservative, complete durable evidence. Ownership is scanned last so a
//! reservation transferred during the scan leaves a visible destination.
use futures_util::TryStreamExt;
use layer2_core::{
    released_runtime::ReleasedLaneRecord,
    sandbox::{Sandbox, SandboxHome, SandboxStatus, WarmSandbox},
    seconds_from_rfc3339, StoreError,
};
use layer3_adapter::agent_sandbox::NativePoolBinding;
use mongodb::bson::{doc, Document};

use super::{majority_collection, MongoColdPoolRetirements, SweepLease};
use crate::store::{
    agent_lifecycle_operations::{canary_admission, released},
    native_home_claims::native_pool_allocation_unresolved,
    native_prepared, native_warm_pools,
    released_runtimes::MongoReleasedRuntimes,
    sandboxes, warm_sandboxes,
};

const LIMIT: i64 = 10_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    ReleaseUnsettled(ReleaseUnsettled),
    ReleaseSelected,
    Target,
    Canary,
    Admission,
    Prepared,
    LegacyWarm,
    Sandbox,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReleaseUnsettled {
    pub(crate) agent: Option<ReleaseHoldCause>,
    pub(crate) machine: Option<ReleaseHoldCause>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReleaseHoldCause {
    MissingRecord,
    InvalidPromotionTimestamp,
    RecentPromotion,
}

impl ReleaseHoldCause {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::MissingRecord => "missing_record",
            Self::InvalidPromotionTimestamp => "invalid_promotion_timestamp",
            Self::RecentPromotion => "recent_promotion",
        }
    }
}

impl MongoColdPoolRetirements {
    pub(crate) async fn durable_hold(
        &self,
        lease: &SweepLease,
        binding: &NativePoolBinding,
    ) -> Result<Option<Hold>, StoreError> {
        if let Some(hold) = self.release_evidence_hold(lease, binding).await? {
            return Ok(Some(hold));
        }
        self.reference_hold(binding).await
    }

    pub(crate) async fn release_evidence_hold(
        &self,
        lease: &SweepLease,
        binding: &NativePoolBinding,
    ) -> Result<Option<Hold>, StoreError> {
        let lanes = MongoReleasedRuntimes::open(&self.database, &self.deployment)
            .observe_lanes()
            .await
            .map_err(|_| unavailable("read both released runtime lanes"))?;
        let release_cutoff =
            lease.started_at_seconds() - crate::warm_pools::RELEASE_SETTLE.as_secs() as i64;
        Ok(release_hold(&lanes, binding, release_cutoff))
    }

    pub(crate) async fn reference_hold(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<Option<Hold>, StoreError> {
        let target = majority_collection::<Document>(&self.database, native_warm_pools::COLLECTION)
            .find_one(doc! {"plan.deployment": &self.deployment, "$or": [
                {"plan.config_sha256": &binding.config_sha256},
                {"binding.uid": &binding.uid},
                {"binding.template_uid": &binding.template_uid},
                {"plan.spec.image.uri": &binding.spec.image.uri, "retiring":{"$ne":true},
                    "retired":{"$ne":true}}
            ]})
            .projection(doc! {"_id": 1})
            .await
            .map_err(|_| unavailable("read cold pool target authority"))?;
        if target.is_some() {
            return Ok(Some(Hold::Target));
        }
        if canary_admission::protects_canary_pool(&self.database, &binding.spec).await? {
            return Ok(Some(Hold::Canary));
        }
        if released::protects_cold_pool(&self.database, &binding.spec).await? {
            return Ok(Some(Hold::Admission));
        }

        if self
            .scan(
                native_prepared::COLLECTION,
                doc! {"kind":"reservation"},
                |document| {
                    native_prepared::unowned_for_retirement(document).map(|reservation| {
                        reservation
                            .as_ref()
                            .is_some_and(|warm| warm_uses(warm, binding))
                    })
                },
            )
            .await?
        {
            return Ok(Some(Hold::Prepared));
        }
        if self
            .scan("warm_sandboxes", doc! {}, |document| {
                warm_sandboxes::read(document).map(|warm| warm_uses(&warm, binding))
            })
            .await?
        {
            return Ok(Some(Hold::LegacyWarm));
        }
        if self
            .scan("sandboxes", doc! {}, |document| {
                sandboxes::read_sandbox(document).map(|sandbox| sandbox_uses(&sandbox, binding))
            })
            .await?
        {
            return Ok(Some(Hold::Sandbox));
        }
        Ok(None)
    }

    async fn scan(
        &self,
        collection: &'static str,
        filter: Document,
        mut uses_binding: impl FnMut(&Document) -> Result<bool, layer2_core::sandbox::SandboxStoreError>,
    ) -> Result<bool, StoreError> {
        let mut cursor = majority_collection::<Document>(&self.database, collection)
            .find(filter)
            .limit(LIMIT + 1)
            .await
            .map_err(|_| unavailable(collection))?;
        let mut count = 0;
        while let Some(row) = cursor
            .try_next()
            .await
            .map_err(|_| unavailable(collection))?
        {
            count += 1;
            if count > LIMIT {
                return Err(unavailable(collection));
            }
            if uses_binding(&row).map_err(|_| StoreError::Malformed(collection.into()))? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn release_hold(
    lanes: &[Option<ReleasedLaneRecord>; 2],
    binding: &NativePoolBinding,
    cutoff: i64,
) -> Option<Hold> {
    let lanes = [lanes[0].as_ref(), lanes[1].as_ref()];
    if lanes.iter().all(Option::is_some)
        && lanes.iter().flatten().any(|lane| {
            same_image(&lane.active.image, &binding.spec.image.uri)
                || lane
                    .candidate
                    .as_ref()
                    .is_some_and(|candidate| same_image(&candidate.image, &binding.spec.image.uri))
        })
    {
        return Some(Hold::ReleaseSelected);
    }
    let [agent, machine] = lanes.map(|lane| {
        let Some(lane) = lane else {
            return Some(ReleaseHoldCause::MissingRecord);
        };
        match seconds_from_rfc3339(&lane.active.promoted_at) {
            None => Some(ReleaseHoldCause::InvalidPromotionTimestamp),
            Some(seconds) if seconds > cutoff.max(0) as u64 => {
                Some(ReleaseHoldCause::RecentPromotion)
            }
            Some(_) => None,
        }
    });
    (agent.is_some() || machine.is_some())
        .then_some(Hold::ReleaseUnsettled(ReleaseUnsettled { agent, machine }))
}

pub(crate) fn same_image(left: &str, right: &str) -> bool {
    left == right
        || canary_admission::image_digest(left)
            .zip(canary_admission::image_digest(right))
            .is_some_and(|(left, right)| left == right)
}

fn home_uses(home: &SandboxHome, binding: &NativePoolBinding) -> bool {
    if home.released {
        // Release is final only when the retained authorities agree on which
        // Claim was cleaned. Conflicting evidence cannot clear any definition.
        return match home.native_pool.as_deref() {
            Some(native) => native_pool_allocation_unresolved(home, native),
            None => home
                .receipt
                .as_ref()
                .is_some_and(|receipt| receipt.native_authority.is_some()),
        };
    }
    let matches = |other: &NativePoolBinding| {
        other.uid == binding.uid
            || other.template_uid == binding.template_uid
            || other.config_sha256 == binding.config_sha256
    };
    home.native_pool
        .as_ref()
        .is_some_and(|pool| matches(&pool.request.pool))
        || home
            .receipt
            .as_ref()
            .and_then(|receipt| receipt.native_authority.as_ref())
            .is_some_and(|origin| matches(&origin.claim.request.pool))
}

fn warm_uses(warm: &WarmSandbox, binding: &NativePoolBinding) -> bool {
    if warm.home.as_deref().is_some_and(|home| {
        (home.released || warm.state.owns_runtime()) && home_uses(home, binding)
    }) {
        return true;
    }
    if !warm.state.owns_runtime() {
        return false;
    }
    let unbound = warm
        .home
        .as_ref()
        .is_none_or(|home| home.native_pool.is_none());
    unbound && same_image(&warm.plan.runtime_version, &binding.spec.image.uri)
}

fn sandbox_uses(sandbox: &Sandbox, binding: &NativePoolBinding) -> bool {
    let lifecycle = &sandbox.lifecycle;
    if lifecycle
        .home
        .as_deref()
        .is_some_and(|home| home_uses(home, binding))
        || lifecycle
            .superseded_homes
            .iter()
            .any(|old| home_uses(&old.home, binding))
    {
        return true;
    }
    if sandbox.status == SandboxStatus::Retired {
        return false;
    }

    if sandbox.runtime_update_request().is_some_and(|update| {
        update.completed_at.is_none() && same_image(&update.target_version, &binding.spec.image.uri)
    }) {
        return true;
    }
    if lifecycle
        .home
        .as_ref()
        .is_some_and(|home| home.native_pool.is_some())
    {
        return false;
    }
    let runtime = sandbox.retained_runtime_binding();
    if let Some(runtime) = runtime {
        return same_image(&runtime.runtime_version, &binding.spec.image.uri);
    }
    if matches!(
        sandbox.status,
        SandboxStatus::Provisioning
            | SandboxStatus::Installing
            | SandboxStatus::Reviving
            | SandboxStatus::Rotating
    ) || lifecycle.runtime_provision.is_some()
        || lifecycle.failed_provision.is_some()
        || lifecycle.home_recovery.is_some()
        || lifecycle.unpublished_recovery.is_some()
    {
        return sandbox
            .profile
            .content
            .runtime_image
            .as_deref()
            .is_none_or(|image| same_image(image, &binding.spec.image.uri));
    }
    false
}

fn unavailable(operation: &str) -> StoreError {
    StoreError::Unavailable(format!("cold pool dependency check: {operation}"))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{change_released_home_receipt_claim, released_native_home};
    use super::*;
    use layer2_core::sandbox::SandboxNativePool;
    use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

    #[test]
    fn cold_retirement_holds_unbound_preparation_and_suspended_home() {
        let binding = super::super::tests::binding();
        let prepared = crate::store::native_prepared::tests::plan();
        let warm =
            WarmSandbox::new(prepared.warm_plan().clone(), "2025-01-01T00:00:00Z".into()).unwrap();
        assert!(warm.home.is_none());
        assert!(warm_uses(&warm, &binding));

        let mut sandbox = crate::store::agent_access_fixtures::sandbox("cold-retained");
        let mut home = SandboxHome::reserve(&sandbox.id, binding.spec.home.clone()).unwrap();
        home.native_pool = Some(Box::new(SandboxNativePool {
            request: NativePoolClaimRequest {
                pool: binding.clone(),
                home: home.request.clone(),
                runtime_generation: 1,
            },
            claim: None,
            cleanup: None,
            cleaned: false,
        }));
        sandbox.status = SandboxStatus::Paused;
        sandbox.runtime = None;
        sandbox.lifecycle.home = Some(Box::new(home));
        assert!(sandbox_uses(&sandbox, &binding));
    }

    #[test]
    fn cold_retirement_rechecks_released_native_claims() {
        let (consistent, binding) = released_native_home();
        let mut sandbox = sandboxes::read_sandbox(&consistent).unwrap();
        assert!(!sandbox_uses(&sandbox, &binding));
        for field in ["uid", "name"] {
            let mut conflicting = consistent.clone();
            change_released_home_receipt_claim(&mut conflicting, field, "other-claim");
            let sandbox = sandboxes::read_sandbox(&conflicting).unwrap();
            assert!(sandbox_uses(&sandbox, &binding), "{field}");
        }

        let home = sandbox.lifecycle.home.as_mut().unwrap();
        let origin = home
            .receipt
            .as_mut()
            .unwrap()
            .native_authority
            .as_mut()
            .unwrap();
        origin.claim.resource_version = "2".into();
        assert!(!home_uses(home, &binding));
        home.receipt
            .as_mut()
            .unwrap()
            .native_authority
            .as_mut()
            .unwrap()
            .claim
            .sandbox_name = Some("different-member".into());
        assert!(home_uses(home, &binding));

        // An allocation that never had a Claim or an adopted home can
        // legitimately settle with neither receipt.
        home.receipt = None;
        let native = home.native_pool.as_mut().unwrap();
        native.claim = None;
        native.cleanup.as_mut().unwrap().claim = None;
        sandbox.validate().unwrap();
        assert!(!sandbox_uses(&sandbox, &binding));
    }
}
