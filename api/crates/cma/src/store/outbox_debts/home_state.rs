//! Home-storage target and finality validation helpers for outbox debts.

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
        Ok(doc! {
            "op_id": &self.operation_id,
            "origin_fence": signed(self.origin_fence)?,
            "allocation_id": layer2_core::DeterministicKeyTree::runtime_allocation_name(&self.request.sandbox_id),
            "runtime_generation": signed(self.runtime_generation)?,
            "request_digest": self.request.computed_sha256()
        })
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
                    || home.origin_fence == 0
                    || home.origin_fence >= origin.op_fence
                    || home.runtime_generation == 0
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
                    && native.claim.sandbox_name.as_deref() == Some(target.allocation_id.as_str())
                    && native.sandbox_uid == target.allocation_uid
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
    if finality.evidence_id.len() > 256
        || observed.request != initial.request
        || observed.validate().is_err()
        || observed
            .claim
            .as_ref()
            .is_some_and(|claim| !valid_native_claim_identity(claim))
        || initial.claim.as_ref().is_some_and(|prior| {
            observed.claim.as_ref().is_none_or(|claim| {
                claim.name != prior.name
                    || claim.uid != prior.uid
                    || prior
                        .sandbox_name
                        .as_ref()
                        .is_some_and(|name| claim.sandbox_name.as_ref() != Some(name))
            })
        })
        || initial.members.iter().any(|prior| {
            !observed.members.iter().any(|member| {
                member.name == prior.name
                    && member.uid == prior.uid
                    && prior
                        .pvc_uid
                        .as_ref()
                        .is_none_or(|uid| member.pvc_uid.as_ref() == Some(uid))
            })
        })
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
    !targets.is_empty()
        && targets.len() == evidence.len()
        && targets.iter().zip(evidence).all(|(target, proof)| {
            target == &proof.target
                && nonempty(&proof.evidence_id).is_ok()
                && proof.evidence_id.len() <= 256
                && match (target, &proof.observed, &proof.dispatched) {
                    (HomeReleaseTarget::Confirmed(_), None, None) => true,
                    (HomeReleaseTarget::Dispatched(home), None, Some(receipt)) => {
                        let original = receipt.original();
                        receipt.validate().is_ok()
                            && receipt.delete_operation_id() == debt_key
                            && layer3_adapter::provider_request_digest(receipt)
                                .is_ok_and(|id| id == proof.evidence_id)
                            && original.operation_id() == home.operation_id
                            && original.home().request == home.request
                            && original.home().receipt.native_authority.is_none()
                            && Some(original.provider_scope()) == home.request.scope.as_ref()
                    }
                    (HomeReleaseTarget::Reservation(original), Some(observed), None) => {
                        validate_reservation_finality(
                            original,
                            &HomeReservationFinality {
                                evidence_id: proof.evidence_id.clone(),
                                observed: observed.clone(),
                            },
                        )
                        .is_ok()
                    }
                    _ => false,
                }
        })
}
