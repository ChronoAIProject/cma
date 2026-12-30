pub use evidence::*;

use cma_resource_execution_protocol::{digest_text, generation_in_domain, number, opaque_id_text};

verus! {
pub open spec fn barrier_admission_rule(request: &BarrierRequestV1) -> ProtocolResult<()> {
    if request.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else {
        member_identity_rule(&request.member)
    }
}

pub open spec fn barrier_receipt_rule(receipt: &BarrierReceiptV1, request: &BarrierRequestV1) -> ProtocolResult<()> {
    if receipt.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if barrier_admission_rule(request).is_err() {
        barrier_admission_rule(request)
    } else if !same_barrier_request_rule(&receipt.request, request)
        || number(receipt.durable_watermark) != number(request.revocation.watermark) {
        Err(ProtocolError::EvidenceMismatch)
    } else {
        Ok(())
    }
}

pub open spec fn quiescence_rule(state: &QuiescenceV1) -> ProtocolResult<()> {
    if state.effects.high_water <= 9_223_372_036_854_775_807
        && state.effects.unresolved_count as int <= state.effects.high_water
        && state.queues_purged && state.descendants_absent && state.output_closed
        && state.submitters_closed && state.pending_local_effects_settled {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn stop_receipt_rule(value: &StopReceiptV1, request: &BarrierRequestV1) -> ProtocolResult<()> {
    if value.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if barrier_receipt_rule(&value.barrier, request).is_err() {
        barrier_receipt_rule(&value.barrier, request)
    } else if !(request.member is Execution) || number(value.stop_sequence) <= number(value.barrier.barrier_sequence) {
        Err(ProtocolError::EvidenceMismatch)
    } else {
        quiescence_rule(&value.quiescence)
    }
}

pub open spec fn release_receipt_rule(value: &ReleaseReceiptV1, request: &BarrierRequestV1) -> ProtocolResult<()> {
    if value.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if barrier_receipt_rule(&value.barrier, request).is_err() {
        barrier_receipt_rule(&value.barrier, request)
    } else if request.member is Release && number(value.close_sequence) > number(value.barrier.barrier_sequence)
        && value.producers_closed && value.pending_chunks_discarded && value.transport_drained {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn release_permit_rule(permit: &ReleasePermitV1) -> ProtocolResult<()> {
    let capability = basis_capability_rule(&permit.basis);
    if permit.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if execution_basis_validation_rule(&permit.basis).is_err() {
        execution_basis_validation_rule(&permit.basis)
    } else if receiver_challenge_admission(&permit.challenge).is_err() {
        receiver_challenge_admission(&permit.challenge)
    } else if permit.release.receiver.kind != ReceiverKind::ReleaseProducer {
        Err(ProtocolError::AudienceMismatch)
    } else if receiver_keys_match(&permit.release.receiver, &permit.challenge.receiver)
        && (capability is ReadDetails || capability is ReadHistory || capability is ReadArtifacts || capability is ReadFiles) {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}

pub open spec fn release_successor_rule(permit: &ReleasePermitV1, previous: &ReleasePermitV1) -> ProtocolResult<()> {
    if release_permit_rule(permit).is_err() {
        release_permit_rule(permit)
    } else if release_permit_rule(previous).is_err() {
        release_permit_rule(previous)
    } else if !same_release_rule(&permit.release, &previous.release)
        || !same_execution_basis_rule(&permit.basis, &previous.basis)
        || digest_text(&permit.registration) != digest_text(&previous.registration) {
        Err(ProtocolError::EvidenceMismatch)
    } else if number(previous.sequence) == 9_223_372_036_854_775_807 {
        Err(ProtocolError::InvalidIdentity)
    } else if number(permit.sequence) as int == number(previous.sequence) as int + 1
        && opaque_id_text(&permit.challenge.nonce) != opaque_id_text(&previous.challenge.nonce)
        && permit.challenge.created_tick_ms > previous.challenge.created_tick_ms
        && permit.challenge.deadline_tick_ms > previous.challenge.deadline_tick_ms {
        Ok(())
    } else {
        Err(ProtocolError::EvidenceMismatch)
    }
}
}
