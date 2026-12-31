//! Home-storage target and finality validation helpers for outbox debts.

use cma_sandbox_ops::{
    outbox_home::cleanup_extension,
    outbox_home_rules::{
        confirmed_home_allocation, home_dispatch_fence, home_evidence_id_fits,
        home_finality_count_matches, home_finality_evidence, HomeFinalityEvidence, HomeTargetKind,
    },
};

use super::identity::{valid_native_claim_identity, valid_native_home_origin};
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeTarget {
    pub allocation_id: String,
    pub allocation_uid: String,
    pub home: layer3_adapter::HomeVolumeRequest,
    pub receipt: Option<layer3_adapter::HomeVolumeReceipt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "target",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(crate) enum HomeReleaseTarget {
    Dispatched(Box<DispatchedHome>),
    Confirmed(Box<HomeTarget>),
    Reservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
}

/// The exact original dispatch. Its immutable payload survives a late response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DispatchedHome {
    pub request: layer3_adapter::HomeVolumeRequest,
    pub operation_id: String,
    pub origin_fence: u64,
    pub runtime_generation: u64,
}

impl DispatchedHome {
    pub(crate) fn marker(&self) -> Result<Document, WriterError> {
        let mut marker = crate::store::sandbox_admission::atomic_create::allocation_marker(
            &self.operation_id,
            signed(self.origin_fence)?,
            &layer2_core::DeterministicKeyTree::runtime_allocation_name(&self.request.sandbox_id),
            signed(self.runtime_generation)?,
        );
        marker.insert("request_digest", self.request.computed_sha256());
        Ok(marker)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeReleaseFinality {
    pub target: HomeReleaseTarget,
    pub evidence_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched: Option<Box<layer3_adapter::HomeFinalityReceipt>>,
    pub observed: Option<layer3_adapter::agent_sandbox::NativePoolCleanup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeReservationFinality {
    pub evidence_id: String,
    pub observed: layer3_adapter::agent_sandbox::NativePoolCleanup,
}

impl HomeReleaseTarget {
    pub(super) fn validated_identity(
        &self,
        origin: &Origin,
    ) -> Result<(String, bool, String, String), WriterError> {
        Ok(match self {
            Self::Dispatched(home) => {
                nonempty(&home.operation_id)?;
                if home.request.validate().is_err()
                    || home.request.scope.is_none()
                    || home.request.policy.is_native_vct()
                    || home.request.sandbox_id != origin.sandbox_id.as_str()
                    || !home_dispatch_fence(
                        (home.origin_fence, &home.operation_id),
                        (origin.op_fence, &origin.op_id),
                        home.runtime_generation,
                    )
                {
                    return Err(WriterError::Invalid("original Home dispatch"));
                }
                home.marker()?;
                (
                    home.request.volume_id.clone(),
                    false,
                    home.operation_id.clone(),
                    home.origin_fence.to_string(),
                )
            }
            Self::Confirmed(target) => {
                validate_home(target, origin)?;
                match &target
                    .receipt
                    .as_ref()
                    .expect("validated receipt")
                    .native_authority
                {
                    Some(native) => (
                        target.home.volume_id.clone(),
                        true,
                        String::new(),
                        native.claim.request.runtime_generation.to_string(),
                    ),
                    None => (
                        target.home.volume_id.clone(),
                        false,
                        target.allocation_id.clone(),
                        target.allocation_uid.clone(),
                    ),
                }
            }
            Self::Reservation(target) => {
                validate_home_reservation(target, origin)?;
                (
                    target.request.home.volume_id.clone(),
                    true,
                    String::new(),
                    target.request.runtime_generation.to_string(),
                )
            }
        })
    }
}

pub(super) fn validate_home(target: &HomeTarget, origin: &Origin) -> Result<(), WriterError> {
    nonempty(&target.allocation_id)?;
    nonempty(&target.allocation_uid)?;
    let receipt = target
        .receipt
        .as_ref()
        .ok_or(WriterError::Invalid("confirmed home receipt"))?;
    let valid = target.home.sandbox_id == origin.sandbox_id.as_str()
        && receipt.validate_for(&target.home).is_ok()
        && match &receipt.native_authority {
            Some(native) => {
                valid_native_home_origin(native)
                    && confirmed_home_allocation(
                        &target.allocation_id,
                        &target.allocation_uid,
                        native.claim.sandbox_name.as_deref(),
                        &native.sandbox_uid,
                    )
            }
            None => {
                receipt.storage_reference == target.allocation_id
                    && receipt.storage_generation == target.allocation_uid
            }
        };
    if !valid {
        return Err(WriterError::Invalid("original home authority"));
    }
    Ok(())
}

pub(super) fn validate_home_reservation(
    reservation: &layer3_adapter::agent_sandbox::NativePoolCleanup,
    origin: &Origin,
) -> Result<(), WriterError> {
    if reservation.request.home.sandbox_id != origin.sandbox_id.as_str()
        || reservation.validate().is_err()
        || reservation
            .claim
            .as_ref()
            .is_some_and(|claim| !valid_native_claim_identity(claim))
    {
        return Err(WriterError::Invalid("original home reservation authority"));
    }
    Ok(())
}

pub(super) fn validate_reservation_finality(
    initial: &layer3_adapter::agent_sandbox::NativePoolCleanup,
    finality: &HomeReservationFinality,
) -> Result<(), WriterError> {
    nonempty(&finality.evidence_id)?;
    let observed = &finality.observed;
    if !home_evidence_id_fits(&finality.evidence_id)
        || observed.validate().is_err()
        || observed
            .claim
            .as_ref()
            .is_some_and(|claim| !valid_native_claim_identity(claim))
        || !cleanup_extension(initial, observed)
    {
        return Err(WriterError::Invalid("home reservation finality identity"));
    }
    Ok(())
}

pub(super) fn valid_home_group_finality(
    debt_key: &str,
    targets: &[HomeReleaseTarget],
    evidence: &[HomeReleaseFinality],
) -> bool {
    home_finality_count_matches(targets.len(), evidence.len())
        && targets.iter().zip(evidence).all(|(target, proof)| {
            if target != &proof.target
                || nonempty(&proof.evidence_id).is_err()
                || !home_evidence_id_fits(&proof.evidence_id)
            {
                return false;
            }
            let kind = match target {
                HomeReleaseTarget::Confirmed(_) => HomeTargetKind::Confirmed,
                HomeReleaseTarget::Dispatched(_) => HomeTargetKind::Dispatched,
                HomeReleaseTarget::Reservation(_) => HomeTargetKind::Reservation,
            };
            let evidence =
                home_finality_evidence(kind, proof.dispatched.as_ref(), proof.observed.as_ref());
            match (target, evidence) {
                (HomeReleaseTarget::Confirmed(_), HomeFinalityEvidence::Confirmed) => true,
                (
                    HomeReleaseTarget::Dispatched(home),
                    HomeFinalityEvidence::Dispatched(receipt),
                ) => {
                    let original = receipt.original();
                    receipt.validate().is_ok()
                        && receipt.delete_operation_id() == debt_key
                        && layer3_adapter::provider_request_digest(receipt)
                            .is_ok_and(|id| id == proof.evidence_id)
                        && original.matches_original(&home.request, &home.operation_id)
                }
                (
                    HomeReleaseTarget::Reservation(original),
                    HomeFinalityEvidence::Reservation(observed),
                ) => validate_reservation_finality(
                    original,
                    &HomeReservationFinality {
                        evidence_id: proof.evidence_id.clone(),
                        observed: observed.clone(),
                    },
                )
                .is_ok(),
                _ => false,
            }
        })
}
