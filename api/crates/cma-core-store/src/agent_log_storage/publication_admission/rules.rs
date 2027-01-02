//! Pure identity, evidence and position rules for a retained publication.

use crate::{
    agent_log_reader_rules::{
        admission_gate_evidence_valid, classify_admission_read, publication_admission_fits,
        publication_permit_valid, publication_request_fits, AdmissionRead, AdmissionRecordBounds,
        PublicationBinding,
    },
    rules::{segment_digest_shape, SEGMENT_MAX_SEQUENCE},
};
use cma_runtime_wire::agent_process_identity::unsigned_decimal_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateName {
    Segments,
    CapacityRecovery,
}

// Rule — Give each gate its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures stored_gate_name(gate, name)))]
pub fn gate_name(gate: GateName) -> &'static str {
    match gate {
        GateName::Segments => "agent_log_segments_v1",
        GateName::CapacityRecovery => "agent_log_capacity_recovery_v1",
    }
}

// Rule — Read a gate only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(gate => ensures gate_from_stored_name(name, gate)))]
pub fn stored_gate(name: &str) -> Option<GateName> {
    if name == "agent_log_segments_v1" {
        Some(GateName::Segments)
    } else if name == "agent_log_capacity_recovery_v1" {
        Some(GateName::CapacityRecovery)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateProof {
    pub name: GateName,
    pub revision: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionKind {
    Activation,
    Rollover,
    CapacityRecovery,
}

// Rule — Give each admission kind its own stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures stored_kind_name(kind, name)))]
pub fn admission_kind_name(kind: AdmissionKind) -> &'static str {
    match kind {
        AdmissionKind::Activation => "activation",
        AdmissionKind::Rollover => "rollover",
        AdmissionKind::CapacityRecovery => "capacity_recovery",
    }
}

// Rule — Read an admission kind only from its exact stored name.
#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures kind_from_stored_name(name, kind)))]
pub fn stored_admission_kind(name: &str) -> Option<AdmissionKind> {
    if name == "activation" {
        Some(AdmissionKind::Activation)
    } else if name == "rollover" {
        Some(AdmissionKind::Rollover)
    } else if name == "capacity_recovery" {
        Some(AdmissionKind::CapacityRecovery)
    } else {
        None
    }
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

// Rule — Render the exact UTF-8 byte lengths and verbatim fields in their original colon-delimited order.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded => ensures publication_identity_frame(agent, incarnation, key, encoded@)))]
pub fn identity_frame(agent: &str, incarnation: &str, key: &str) -> String {
    let mut encoded = unsigned_decimal_text(agent.as_bytes().len() as u64);
    encoded.push_str(":");
    encoded.push_str(agent);
    encoded.push_str(":");
    encoded.push_str(incarnation);
    encoded.push_str(":");
    encoded.push_str(&unsigned_decimal_text(key.as_bytes().len() as u64));
    encoded.push_str(":");
    encoded.push_str(key);
    encoded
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

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures exact_publication_receipt(receipt, appended_parsed, admitted_parsed, valid)))]
pub fn receipt_valid(receipt: &Stored<'_>, appended_parsed: bool, admitted_parsed: bool) -> bool {
    receipt_inputs_fit(receipt)
        && receipt.id
            == identity_frame(receipt.agent, receipt.incarnation, receipt.request.key).as_str()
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
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(retained@[index as int] != observed@[index as int]);
                assert(retained_digest.bytes@ != observed_digest.bytes@);
            }
            return classify_admission_read(stored, requested, false);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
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

/// Rule — A stored admission needs its format, Agent revision and sequence as signed 64-bit integers.
#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures admission_counters_rule(format, revision, sequence, signed)))]
pub fn counters_signed(format: bool, revision: bool, sequence: bool) -> bool {
    format && revision && sequence
}
