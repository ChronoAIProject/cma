//! Pure identity, evidence and position rules for a retained publication.

use crate::{
    agent_log_reader_rules::{
        admission_gate_evidence_valid, classify_admission_read, publication_admission_fits,
        publication_permit_valid, publication_request_fits, AdmissionRead, AdmissionRecordBounds,
        PublicationBinding,
    },
    rules::{segment_digest_shape, SEGMENT_MAX_SEQUENCE},
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg(verus_keep_ghost)]
use vstd::prelude::proof;
#[cfg(verus_keep_ghost)]
use vstd::string::StringSliceAdditionalSpecFns;
#[cfg(not(verus_keep_ghost))]
macro_rules! proof {
    ($($step:tt)*) => {};
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
pub enum GateName {
    #[cfg_attr(not(verus_keep_ghost), serde(rename = "agent_log_segments_v1"))]
    Segments,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(rename = "agent_log_capacity_recovery_v1")
    )]
    CapacityRecovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GateProof {
    pub name: GateName,
    pub revision: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum AdmissionKind {
    Activation,
    Rollover,
    CapacityRecovery,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DigestKind {
    Generic,
    Reserved(u8),
    UserDefined(u8),
    Driver(u8),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Fingerprint<'a> {
    pub kind: DigestKind,
    pub bytes: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Request<'a> {
    pub key: &'a str,
    pub appended_at: &'a str,
    pub digest: Fingerprint<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_publication_request(request, time_parsed, valid)))]
pub fn request_valid(request: &Request<'_>, time_parsed: bool) -> bool {
    publication_request_fits(
        request.key.as_bytes().len(),
        request.appended_at.as_bytes().len(),
    ) && segment_digest_shape(
        matches!(request.digest.kind, DigestKind::Generic),
        request.digest.bytes.len(),
    ) && time_parsed
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IdentityPart<'a> {
    ByteLength(usize),
    Text(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IdentityFrame<'a> {
    pub parts: [IdentityPart<'a>; 5],
    pub separator: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures publication_identity_frame(agent, incarnation, key, frame)))]
pub fn identity_frame<'a>(agent: &'a str, incarnation: &'a str, key: &'a str) -> IdentityFrame<'a> {
    IdentityFrame {
        parts: [
            IdentityPart::ByteLength(agent.as_bytes().len()),
            IdentityPart::Text(agent),
            IdentityPart::Text(incarnation),
            IdentityPart::ByteLength(key.as_bytes().len()),
            IdentityPart::Text(key),
        ],
        separator: ":",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Stored<'a> {
    pub id: &'a str,
    pub format: i64,
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub owner: &'a str,
    pub revision: i64,
    pub sequence: i64,
    pub request: Request<'a>,
    pub kind: AdmissionKind,
    pub writer: GateProof,
    pub recovery: Option<GateProof>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures publication_receipt_inputs(receipt, valid)))]
pub fn receipt_inputs_fit(receipt: &Stored<'_>) -> bool {
    let bounds = AdmissionRecordBounds {
        format: receipt.format,
        agent_bytes: receipt.agent.as_bytes().len(),
        incarnation_bytes: receipt.incarnation.as_bytes().len(),
        owner_bytes: receipt.owner.as_bytes().len(),
        agent_revision: receipt.revision,
        sequence: receipt.sequence,
    };
    publication_admission_fits(&bounds, SEGMENT_MAX_SEQUENCE)
        && publication_request_fits(
            receipt.request.key.as_bytes().len(),
            receipt.request.appended_at.as_bytes().len(),
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_publication_receipt(receipt, rendered_id, appended_parsed, admitted_parsed, valid)))]
pub fn receipt_valid(
    receipt: &Stored<'_>,
    rendered_id: &str,
    appended_parsed: bool,
    admitted_parsed: bool,
) -> bool {
    receipt_inputs_fit(receipt)
        && receipt.id == rendered_id
        && request_valid(&receipt.request, appended_parsed)
        && admitted_parsed
        && admission_gate_evidence_valid(
            (
                matches!(receipt.writer.name, GateName::Segments),
                receipt.writer.revision,
            ),
            matches!(receipt.kind, AdmissionKind::CapacityRecovery),
            match receipt.recovery {
                Some(proof) => Some((
                    matches!(proof.name, GateName::CapacityRecovery),
                    proof.revision,
                )),
                None => None,
            },
        )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_publication_binding(stored, requested, retained_digest, observed_digest, result)))]
pub fn binding(
    stored: &PublicationBinding<'_>,
    requested: &PublicationBinding<'_>,
    retained_digest: Fingerprint<'_>,
    observed_digest: Fingerprint<'_>,
) -> AdmissionRead {
    let subtype_matches = match (retained_digest.kind, observed_digest.kind) {
        (DigestKind::Generic, DigestKind::Generic) => true,
        (DigestKind::Reserved(left), DigestKind::Reserved(right))
        | (DigestKind::UserDefined(left), DigestKind::UserDefined(right))
        | (DigestKind::Driver(left), DigestKind::Driver(right)) => left == right,
        _ => false,
    };
    let retained = retained_digest.bytes;
    let observed = observed_digest.bytes;
    if !subtype_matches || retained.len() != observed.len() {
        return classify_admission_read(stored, requested, false);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= retained.len(), retained.len() == observed.len(),
            retained@ == retained_digest.bytes@, observed@ == observed_digest.bytes@,
            subtype_matches, retained_digest.kind == observed_digest.kind,
            forall |i: int| 0 <= i < index ==> retained@[i] == observed@[i],
        decreases retained.len() - index
    ))]
    while index < retained.len() {
        if retained[index] != observed[index] {
            proof! {
                assert(retained@[index as int] != observed@[index as int]);
                assert(retained_digest.bytes@ != observed_digest.bytes@);
            }
            return classify_admission_read(stored, requested, false);
        }
        index += 1;
    }
    proof! {
        assert(retained@ =~= observed@);
    }
    classify_admission_read(stored, requested, true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_publication_permit(binding, retained, requested, captured, observed, valid)))]
pub fn permits(
    binding: AdmissionRead,
    retained: AdmissionKind,
    requested: AdmissionKind,
    captured: (u64, u64),
    observed: (u64, u64),
) -> bool {
    publication_permit_valid(
        matches!(binding, AdmissionRead::Current)
            && matches!(
                (retained, requested),
                (AdmissionKind::Activation, AdmissionKind::Activation)
                    | (AdmissionKind::Rollover, AdmissionKind::Rollover)
                    | (
                        AdmissionKind::CapacityRecovery,
                        AdmissionKind::CapacityRecovery
                    )
            ),
        captured,
        observed,
        SEGMENT_MAX_SEQUENCE as u64,
    )
}
