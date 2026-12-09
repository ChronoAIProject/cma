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
    Confirmed(Box<HomeTarget>),
    Reservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HomeReleaseFinality {
    pub target: HomeReleaseTarget,
    pub evidence_id: String,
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
    targets: &[HomeReleaseTarget],
    evidence: &[HomeReleaseFinality],
) -> bool {
    !targets.is_empty()
        && targets.len() == evidence.len()
        && targets.iter().zip(evidence).all(|(target, proof)| {
            target == &proof.target
                && nonempty(&proof.evidence_id).is_ok()
                && proof.evidence_id.len() <= 256
                && match (target, &proof.observed) {
                    (HomeReleaseTarget::Confirmed(_), None) => true,
                    (HomeReleaseTarget::Reservation(original), Some(observed)) => {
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
