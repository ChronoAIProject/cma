//! Home-storage target and finality validation helpers for outbox debts.

use crate::{
    outbox_home::cleanup_extension,
    outbox_home_rules::{home_finality_evidence, HomeFinalityEvidence, HomeTargetKind},
    outbox_record_rules::{
        confirmed_home_target, home_group_finality, home_reservation_finality,
        home_reservation_target, home_target_finality, original_home_dispatch,
        ConfirmedHomeEvidence, HomeProof, HomeRequestFacts,
    },
};

use super::identity::{valid_native_claim_identity, valid_native_home_origin};
use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeTarget {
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
pub enum HomeReleaseTarget {
    Dispatched(Box<DispatchedHome>),
    Confirmed(Box<HomeTarget>),
    Reservation(Box<layer3_adapter::agent_sandbox::NativePoolCleanup>),
}

/// The exact original dispatch. Its immutable payload survives a late response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchedHome {
    pub request: layer3_adapter::HomeVolumeRequest,
    pub operation_id: String,
    pub origin_fence: u64,
    pub runtime_generation: u64,
}

impl DispatchedHome {
    // formal: no decision — Name the allocation, its operation, both counters and the request digest.
    pub fn marker(&self) -> Result<Document, WriterError> {
        let mut marker =
            cma_core_store::create_rollback::create_allocation_dispatch::allocation_marker(
                &self.operation_id,
                signed(self.origin_fence)?,
                &cma_types::DeterministicKeyTree::runtime_allocation_name(&self.request.sandbox_id),
                signed(self.runtime_generation)?,
            );
        marker.insert("request_digest", self.request.computed_sha256());
        Ok(marker)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeReleaseFinality {
    pub target: HomeReleaseTarget,
    pub evidence_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatched: Option<Box<layer3_adapter::HomeFinalityReceipt>>,
    pub observed: Option<layer3_adapter::agent_sandbox::NativePoolCleanup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeReservationFinality {
    pub evidence_id: String,
    pub observed: layer3_adapter::agent_sandbox::NativePoolCleanup,
}

impl HomeReleaseTarget {
    // formal: core — Check the target against the origin of its debt, then name its Home. | outbox_record_rules::original_home_dispatch
    pub fn validated_identity(
        &self,
        origin: &Origin,
    ) -> Result<(String, bool, String, String), WriterError> {
        Ok(match self {
            Self::Dispatched(home) => {
                nonempty(&home.operation_id)?;
                if !original_home_dispatch(
                    HomeRequestFacts {
                        valid: home.request.validate().is_ok(),
                        scoped: home.request.scope.is_some(),
                        native: home.request.policy.is_native_vct(),
                        sandbox: &home.request.sandbox_id,
                    },
                    origin.sandbox_id.as_str(),
                    (home.origin_fence, &home.operation_id),
                    (origin.op_fence, &origin.op_id),
                    home.runtime_generation,
                ) {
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

// formal: core — Name the allocation, require its receipt, then compare the receipt. | outbox_record_rules::confirmed_home_target
pub fn validate_home(target: &HomeTarget, origin: &Origin) -> Result<(), WriterError> {
    nonempty(&target.allocation_id)?;
    nonempty(&target.allocation_uid)?;
    let receipt = target
        .receipt
        .as_ref()
        .ok_or(WriterError::Invalid("confirmed home receipt"))?;
    let evidence = match &receipt.native_authority {
        Some(native) => ConfirmedHomeEvidence::Native {
            valid: valid_native_home_origin(native),
            member: native.claim.sandbox_name.as_deref(),
            member_uid: &native.sandbox_uid,
        },
        None => ConfirmedHomeEvidence::Ordinary {
            reference: &receipt.storage_reference,
            generation: &receipt.storage_generation,
        },
    };
    if !confirmed_home_target(
        &target.home.sandbox_id,
        origin.sandbox_id.as_str(),
        receipt.validate_for(&target.home).is_ok(),
        (&target.allocation_id, &target.allocation_uid),
        evidence,
    ) {
        return Err(WriterError::Invalid("original home authority"));
    }
    Ok(())
}

// formal: core — Compare the reservation and its Claim with the origin. | outbox_record_rules::home_reservation_target
pub fn validate_home_reservation(
    reservation: &layer3_adapter::agent_sandbox::NativePoolCleanup,
    origin: &Origin,
) -> Result<(), WriterError> {
    if !home_reservation_target(
        &reservation.request.home.sandbox_id,
        origin.sandbox_id.as_str(),
        reservation.validate().is_ok(),
        reservation.claim.as_ref().map(valid_native_claim_identity),
    ) {
        return Err(WriterError::Invalid("original home reservation authority"));
    }
    Ok(())
}

// formal: core — Name the evidence, then compare the observation with the recorded cleanup. | outbox_record_rules::home_reservation_finality
pub fn validate_reservation_finality(
    initial: &layer3_adapter::agent_sandbox::NativePoolCleanup,
    finality: &HomeReservationFinality,
) -> Result<(), WriterError> {
    nonempty(&finality.evidence_id)?;
    let observed = &finality.observed;
    if !home_reservation_finality(
        &finality.evidence_id,
        observed.validate().is_ok(),
        observed.claim.as_ref().map(valid_native_claim_identity),
        cleanup_extension(initial, observed),
    ) {
        return Err(WriterError::Invalid("home reservation finality identity"));
    }
    Ok(())
}

// formal: core — Match each target with the proof at its place and ask for the whole group. | outbox_record_rules::home_group_finality
pub fn valid_home_group_finality(
    debt_key: &str,
    targets: &[HomeReleaseTarget],
    evidence: &[HomeReleaseFinality],
) -> bool {
    let mut finals = Vec::with_capacity(evidence.len());
    for (place, proof) in evidence.iter().enumerate() {
        finals.push(
            targets
                .get(place)
                .is_some_and(|target| home_is_final(debt_key, target, proof)),
        );
    }
    home_group_finality(targets.len(), &finals)
}

// formal: core — Compare the target and the evidence name, then the converted evidence of the original records. | outbox_record_rules::home_target_finality
fn home_is_final(debt_key: &str, target: &HomeReleaseTarget, proof: &HomeReleaseFinality) -> bool {
    let receipt_id = proof
        .dispatched
        .as_ref()
        .and_then(|receipt| layer3_adapter::provider_request_digest(receipt).ok());
    home_target_finality(
        target == &proof.target,
        &proof.evidence_id,
        nonempty(&proof.evidence_id).is_ok(),
        debt_key,
        home_proof(target, proof, receipt_id.as_deref()),
    )
}

// formal: blocked — Pair the kind of the target with its own receipt and keep each answer of the original records. | layer3_adapter receipts | The records of the adapter have no proved form. | outbox_record_storage::a_home_group_ends_only_with_the_proof_of_each_original_home
fn home_proof<'a>(
    target: &HomeReleaseTarget,
    proof: &'a HomeReleaseFinality,
    receipt_id: Option<&'a str>,
) -> HomeProof<'a> {
    let kind = match target {
        HomeReleaseTarget::Confirmed(_) => HomeTargetKind::Confirmed,
        HomeReleaseTarget::Dispatched(_) => HomeTargetKind::Dispatched,
        HomeReleaseTarget::Reservation(_) => HomeTargetKind::Reservation,
    };
    let evidence = home_finality_evidence(kind, proof.dispatched.as_ref(), proof.observed.as_ref());
    match (target, evidence) {
        (HomeReleaseTarget::Confirmed(_), HomeFinalityEvidence::Confirmed) => HomeProof::Confirmed,
        (HomeReleaseTarget::Dispatched(home), HomeFinalityEvidence::Dispatched(receipt)) => {
            HomeProof::Dispatched {
                valid: receipt.validate().is_ok(),
                original: receipt
                    .original()
                    .matches_original(&home.request, &home.operation_id),
                operation: receipt.delete_operation_id(),
                receipt_id,
            }
        }
        (HomeReleaseTarget::Reservation(original), HomeFinalityEvidence::Reservation(observed)) => {
            HomeProof::Reservation {
                finished: validate_reservation_finality(
                    original,
                    &HomeReservationFinality {
                        evidence_id: proof.evidence_id.clone(),
                        observed: observed.clone(),
                    },
                )
                .is_ok(),
            }
        }
        _ => HomeProof::Mismatched,
    }
}
