//! Retire the recorded allocation and confirm final storage absence.

use std::sync::Arc;

use layer3_adapter::{
    agent_sandbox::{NativePoolCleanup, NativePoolControl, NativePoolHomeOrigin, NativePoolMember},
    AdapterError, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeScope, HomeVolumeStore,
    SandboxAdapter,
};
use mongodb::bson::{self, Bson, Document};
use serde::Deserialize;

use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimToken, DebtCandidate, DebtPayload, HomeReleaseFinality,
    HomeReleaseTarget, HomeReservationFinality, HomeTarget,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeReleaseFailure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

const AUTHORITY_MISMATCH: HomeReleaseFailure =
    HomeReleaseFailure::Permanent(AttemptError::AuthorityMismatch);

/// Supply the original allocation's lasting admission fence and retained provider authority.
/// The implementation must verify exact owner, Sandbox and effect custody.
#[async_trait::async_trait]
pub(crate) trait HomeRetirementAuthority: Send + Sync {
    async fn fence_allocator(
        &self,
        debt: &DebtCandidate,
        target: &HomeReleaseTarget,
        effect: &str,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<(), HomeReleaseFailure>;

    /// Qualify every recorded source, including a binding or reservation without a home.
    /// An absent document or unqualified provider lookup supplies no release authority.
    async fn recover_migrated(
        &self,
        debt: &DebtCandidate,
        recorded: &Document,
    ) -> Result<RecoveredHome, HomeReleaseFailure>;

    /// Keep new provider identities across lost replies, member handoff and retries.
    /// Read back any earlier discovery and refuse conflicting identities.
    async fn checkpoint_cleanup(
        &self,
        claim: &ClaimToken,
        effect: &str,
        prior: &NativePoolCleanup,
        observed: &NativePoolCleanup,
    ) -> Result<NativePoolCleanup, HomeReleaseFailure>;
}

pub(crate) struct RecoveredHome {
    pub target: HomeReleaseTarget,
    pub reservation_operation: Option<String>,
}

pub(crate) struct HomeRelease {
    adapter: Arc<dyn SandboxAdapter>,
    authority: Arc<dyn HomeRetirementAuthority>,
}

impl HomeRelease {
    pub(crate) fn new(
        adapter: Arc<dyn SandboxAdapter>,
        authority: Arc<dyn HomeRetirementAuthority>,
    ) -> Self {
        Self { adapter, authority }
    }

    pub(super) async fn settle(
        &self,
        debt: &DebtCandidate,
        claim: &ClaimToken,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<AttemptResult, HomeReleaseFailure> {
        match &debt.payload {
            DebtPayload::Home(target) => {
                let proof = self
                    .release(
                        debt,
                        claim,
                        HomeReleaseTarget::Confirmed(target.clone()),
                        current,
                    )
                    .await?;
                Ok(AttemptResult::Settled {
                    evidence_id: proof.evidence_id,
                })
            }
            DebtPayload::HomeReservation(target) => {
                let proof = self
                    .release(
                        debt,
                        claim,
                        HomeReleaseTarget::Reservation(target.clone()),
                        current,
                    )
                    .await?;
                let observed = proof.observed.ok_or_else(proof_unavailable)?;
                Ok(AttemptResult::ReservationSettled {
                    finality: Box::new(HomeReservationFinality {
                        evidence_id: proof.evidence_id,
                        observed,
                    }),
                })
            }
            DebtPayload::HomeGroup(targets) => {
                if targets.is_empty() {
                    return Err(HomeReleaseFailure::Permanent(AttemptError::InvalidPayload));
                }
                let mut finality = Vec::with_capacity(targets.len());
                for target in targets {
                    finality.push(self.release(debt, claim, target.clone(), current).await?);
                }
                Ok(AttemptResult::HomeGroupSettled { finality })
            }
            DebtPayload::MigratedHome(recorded) => {
                require_current(current)?;
                let recovered = self.authority.recover_migrated(debt, recorded).await?;
                verify_migrated_target(recorded, &recovered)?;
                let proof = self.release(debt, claim, recovered.target, current).await?;
                Ok(AttemptResult::Settled {
                    evidence_id: proof.evidence_id,
                })
            }
            _ => Err(HomeReleaseFailure::Permanent(AttemptError::InvalidPayload)),
        }
    }

    async fn release(
        &self,
        debt: &DebtCandidate,
        claim: &ClaimToken,
        target: HomeReleaseTarget,
        current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<HomeReleaseFinality, HomeReleaseFailure> {
        let (original, attachment) = match &target {
            HomeReleaseTarget::Confirmed(home) => {
                let (cleanup, attachment) = confirmed(&debt.sandbox_id, home)?;
                (cleanup, Some(attachment))
            }
            HomeReleaseTarget::Reservation(cleanup) => (cleanup.as_ref().clone(), None),
        };
        original.validate().map_err(provider_failure)?;
        let home = &original.request.home;
        if home.sandbox_id != debt.sandbox_id {
            return Err(AUTHORITY_MISMATCH);
        }
        if !home.policy.is_native_vct() {
            return Err(proof_unavailable());
        }
        let identity = digest(&target)?;
        let key = debt.effect_key("release", &identity);
        let effect = key
            .as_ref()
            .map_or(debt.debt_key.as_str(), |key| key.as_str());
        let storage = self.adapter.home_volumes().ok_or_else(proof_unavailable)?;
        if !home
            .scope
            .as_ref()
            .is_some_and(|scope| storage.accepts_scope(scope))
        {
            return Err(AUTHORITY_MISMATCH);
        }
        let pools = self
            .adapter
            .native_pools_for_home(home)
            .map_err(provider_failure)?
            .ok_or_else(proof_unavailable)?;
        require_current(current)?;
        self.authority
            .fence_allocator(debt, &target, effect, current)
            .await?;
        require_current(current)?;

        // Load the durable plan before read-only discovery, since a prior attempt
        // may already have deleted a resource whose exact UID must still be proved absent.
        let retained = self
            .authority
            .checkpoint_cleanup(claim, effect, &original, &original)
            .await?;
        require_extension(&original, &retained)?;
        let observed = pools
            .plan_cleanup(&retained)
            .await
            .map_err(provider_failure)?;
        require_extension(&retained, &observed)?;
        let durable = if observed == retained {
            observed
        } else {
            require_current(current)?;
            let durable = self
                .authority
                .checkpoint_cleanup(claim, effect, &retained, &observed)
                .await?;
            require_extension(&observed, &durable)?;
            durable
        };
        require_current(current)?;

        clean_and_confirm(pools, storage, &durable, attachment.as_ref(), current).await?;
        let evidence_id = digest(&("home_absent", effect, &identity, &durable))?;
        Ok(HomeReleaseFinality {
            target,
            evidence_id,
            observed: attachment.is_none().then_some(durable),
        })
    }
}

/// The provider resolves retained evidence, but cannot substitute an allocation
/// with a different logical identity or a different original home.
fn verify_migrated_target(
    recorded: &Document,
    recovered: &RecoveredHome,
) -> Result<(), HomeReleaseFailure> {
    let cleanup = match &recovered.target {
        HomeReleaseTarget::Confirmed(target) => confirmed(&target.home.sandbox_id, target)?.0,
        HomeReleaseTarget::Reservation(cleanup) => cleanup.as_ref().clone(),
    };
    cleanup.validate().map_err(provider_failure)?;
    let member = cleanup
        .claim
        .as_ref()
        .and_then(|claim| claim.sandbox_name.as_deref())
        .and_then(|name| cleanup.members.iter().find(|member| member.name == name));
    let generation = cleanup.request.runtime_generation;
    let mismatch = AUTHORITY_MISMATCH;
    if let Ok(binding) = recorded.get_document("legacy_runtime") {
        let runtime_id = binding.get_str("runtime_id").map_err(|_| mismatch)?;
        let recorded_identity = runtime_id
            .strip_prefix("agent-sandbox:")
            .and_then(|payload| payload.split_once(':'))
            .filter(|(name, uid)| !name.is_empty() && !uid.is_empty() && !uid.contains(':'))
            .ok_or(mismatch)?;
        if member.map(|m| (m.name.as_str(), m.uid.as_str())) != Some(recorded_identity)
            || binding
                .get("provision_generation")
                .is_some_and(|value| recorded_generation(value) != Some(generation))
        {
            return Err(mismatch);
        }
    }
    if let Ok(reservation) = recorded.get_document("legacy_runtime_provision") {
        let operation = reservation.get_str("operation_id").map_err(|_| mismatch)?;
        if recovered.reservation_operation.as_deref() != Some(operation)
            || reservation.get("generation").and_then(recorded_generation) != Some(generation)
        {
            return Err(mismatch);
        }
    }
    if let Some(home) = recorded.get("legacy_home") {
        verify_recorded_home(home, &cleanup, member)?;
    }
    Ok(())
}

#[derive(Deserialize)]
struct RecordedHome {
    request: RecordedHomeIdentity,
    receipt: Option<RecordedHomeIdentity>,
    native_pool: Option<layer2_core::sandbox::SandboxNativePool>,
    #[serde(flatten)]
    identity: RecordedHomeIdentity,
}

#[derive(Deserialize)]
struct RecordedHomeIdentity {
    sandbox_id: Option<String>,
    volume_id: Option<String>,
    scope: Option<HomeVolumeScope>,
    policy: Option<HomeVolumePolicy>,
    request_sha256: Option<String>,
    storage_reference: Option<String>,
    storage_generation: Option<String>,
    native_authority: Option<NativePoolHomeOrigin>,
}

fn verify_recorded_home(
    home: &Bson,
    recovered: &NativePoolCleanup,
    member: Option<&NativePoolMember>,
) -> Result<(), HomeReleaseFailure> {
    let home: RecordedHome =
        bson::deserialize_from_bson(home.clone()).map_err(|_| AUTHORITY_MISMATCH)?;
    let request = &recovered.request.home;
    let digest = request.computed_sha256();
    let reference = member.map(|member| format!("home-{}", member.name));
    let generation = member.and_then(|member| member.pvc_uid.as_ref());
    for identity in [Some(home.identity), Some(home.request), home.receipt]
        .into_iter()
        .flatten()
    {
        if identity
            .sandbox_id
            .as_ref()
            .is_some_and(|id| id != &request.sandbox_id)
            || identity
                .volume_id
                .as_ref()
                .is_some_and(|id| id != &request.volume_id)
            || identity
                .scope
                .as_ref()
                .is_some_and(|scope| Some(scope) != request.scope.as_ref())
            || identity
                .policy
                .as_ref()
                .is_some_and(|policy| policy != &request.policy)
            || identity
                .request_sha256
                .as_ref()
                .is_some_and(|value| value != &digest)
            || identity
                .storage_reference
                .as_ref()
                .is_some_and(|value| Some(value) != reference.as_ref())
            || identity
                .storage_generation
                .as_ref()
                .is_some_and(|value| Some(value) != generation)
        {
            return Err(AUTHORITY_MISMATCH);
        }
        if let Some(origin) = identity.native_authority {
            let name = origin
                .claim
                .sandbox_name
                .clone()
                .ok_or(AUTHORITY_MISMATCH)?;
            require_extension(
                &NativePoolCleanup {
                    request: origin.claim.request.clone(),
                    claim: Some(origin.claim),
                    members: vec![NativePoolMember {
                        name,
                        uid: origin.sandbox_uid,
                        pvc_uid: Some(origin.pvc_uid),
                    }],
                },
                recovered,
            )?;
        }
    }
    if let Some(pool) = home.native_pool {
        require_extension(
            &NativePoolCleanup {
                request: pool.request,
                claim: pool.claim,
                members: Vec::new(),
            },
            recovered,
        )?;
        if let Some(cleanup) = pool.cleanup {
            require_extension(&cleanup, recovered)?;
        }
    }
    Ok(())
}

fn recorded_generation(value: &Bson) -> Option<u64> {
    match value {
        Bson::Int32(number) => u64::try_from(*number).ok(),
        Bson::Int64(number) => u64::try_from(*number).ok(),
        _ => None,
    }
}

async fn clean_and_confirm(
    pools: &dyn NativePoolControl,
    storage: &dyn HomeVolumeStore,
    durable: &NativePoolCleanup,
    attachment: Option<&HomeVolumeAttachment>,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<(), HomeReleaseFailure> {
    require_current(current)?;
    // The provider re-observes the exact Claim, Sandbox and all owned Pods
    // before checking controller-owned PVC finality, including PVC 404.
    pools
        .cleanup_permanent_home(durable)
        .await
        .map_err(provider_failure)?;
    require_current(current)?;
    if let Some(attachment) = attachment {
        storage
            .confirm_allocation_absent(attachment)
            .await
            .map_err(provider_failure)?;
    }
    require_current(current)
}

fn confirmed(
    sandbox: &str,
    target: &HomeTarget,
) -> Result<(NativePoolCleanup, HomeVolumeAttachment), HomeReleaseFailure> {
    let receipt = target.receipt.as_ref().ok_or_else(proof_unavailable)?;
    let attachment = HomeVolumeAttachment {
        request: target.home.clone(),
        receipt: receipt.clone(),
    };
    attachment.validate_for(sandbox).map_err(provider_failure)?;
    let origin = receipt
        .native_authority
        .as_ref()
        .ok_or_else(proof_unavailable)?;
    if origin.claim.sandbox_name.as_ref() != Some(&target.allocation_id)
        || origin.sandbox_uid != target.allocation_uid
    {
        return Err(AUTHORITY_MISMATCH);
    }
    Ok((
        NativePoolCleanup {
            request: origin.claim.request.clone(),
            claim: Some(origin.claim.clone()),
            members: vec![NativePoolMember {
                name: target.allocation_id.clone(),
                uid: target.allocation_uid.clone(),
                pvc_uid: Some(origin.pvc_uid.clone()),
            }],
        },
        attachment,
    ))
}

fn require_extension(
    prior: &NativePoolCleanup,
    observed: &NativePoolCleanup,
) -> Result<(), HomeReleaseFailure> {
    observed.validate().map_err(provider_failure)?;
    let replaced_claim = prior.claim.as_ref().is_some_and(|prior| {
        observed.claim.as_ref().is_none_or(|observed| {
            prior.name != observed.name
                || prior.uid != observed.uid
                || prior
                    .sandbox_name
                    .as_ref()
                    .is_some_and(|name| observed.sandbox_name.as_ref() != Some(name))
        })
    });
    let lost_member = prior.members.iter().any(|prior| {
        !observed.members.iter().any(|observed| {
            prior.name == observed.name
                && prior.uid == observed.uid
                && prior
                    .pvc_uid
                    .as_ref()
                    .is_none_or(|uid| observed.pvc_uid.as_ref() == Some(uid))
        })
    });
    if observed.request != prior.request || replaced_claim || lost_member {
        return Err(AUTHORITY_MISMATCH);
    }
    Ok(())
}

fn require_current(current: &dyn Fn() -> bool) -> Result<(), HomeReleaseFailure> {
    if current() {
        Ok(())
    } else {
        Err(HomeReleaseFailure::CustodyLost)
    }
}

fn proof_unavailable() -> HomeReleaseFailure {
    HomeReleaseFailure::Retry(AttemptError::ProofUnavailable)
}

fn provider_failure(error: AdapterError) -> HomeReleaseFailure {
    match error {
        AdapterError::AccessRevoked => HomeReleaseFailure::CustodyLost,
        AdapterError::Rejected(_) | AdapterError::NativePoolBindingUidMismatch => {
            AUTHORITY_MISMATCH
        }
        AdapterError::Unsupported(_) => proof_unavailable(),
        _ => HomeReleaseFailure::Retry(AttemptError::Unavailable),
    }
}

fn digest(value: &impl serde::Serialize) -> Result<String, HomeReleaseFailure> {
    layer3_adapter::provider_request_digest(value)
        .map_err(|_| HomeReleaseFailure::Permanent(AttemptError::InvalidPayload))
}

#[cfg(test)]
#[path = "home_tests.rs"]
pub(crate) mod tests;
