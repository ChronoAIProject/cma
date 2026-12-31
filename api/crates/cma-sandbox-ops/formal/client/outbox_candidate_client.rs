use cma_sandbox_ops::{credential_material_rules::RetirementVersion, outbox_candidate_rules::*,
    outbox_claim_metadata::ClaimMetadata, outbox_rules::AttemptError};
use cma_types::CompensationDebtKind;
use vstd::prelude::*;

verus! {

pub fn check_candidate_origin_rule() {
    let refused = candidate_origin(ClaimMetadata { revision: Some(9), valid: false }, Ok::<Option<u8>, ()>(Some(7)));
    assert(refused == Err(AttemptError::InvalidEnvelope)); // checks candidate_origin_rule with outbox_candidate_client::check_candidate_origin_rule in outbox_candidate::candidate_admission_and_authority_preserve_exact_inputs
    let accepted = candidate_origin(ClaimMetadata { revision: Some(9), valid: true }, Ok::<Option<u8>, ()>(Some(7)));
    assert(accepted == Ok(Some(7u8)));
}

pub fn check_candidate_payload_rule() {
    let refused = candidate_payload(Err::<u8, u8>(6));
    assert(refused == Err(AttemptError::InvalidPayload)); // checks candidate_payload_rule with outbox_candidate_client::check_candidate_payload_rule in outbox_candidate::candidate_admission_and_authority_preserve_exact_inputs
    let accepted = candidate_payload(Ok::<u8, u8>(7));
    assert(accepted == Ok(7u8));
}

pub fn check_candidate_parked_rule() {
    let malformed = candidate_parked(CompensationDebtKind::CredentialRevoke, CandidateLastError::Other);
    assert(malformed is None); // checks candidate_parked_rule with outbox_candidate_client::check_candidate_parked_rule in outbox_candidate::candidate_parked_reads_stored_tags_without_coercion
    let historical = candidate_parked(CompensationDebtKind::ChannelUnbind, CandidateLastError::Other);
    assert(historical == Some(false));
    let parked = candidate_parked(CompensationDebtKind::CredentialRevoke, CandidateLastError::String("reauthorization_required"));
    assert(parked == Some(true));
}

pub fn check_candidate_authority_rule() {
    let refused = candidate_authority(Ok::<Option<u8>, ()>(Some(7)), Ok::<Option<u8>, ()>(None), None);
    assert(refused == Err(AttemptError::InvalidEnvelope)); // checks candidate_authority_rule with outbox_candidate_client::check_candidate_authority_rule in outbox_candidate::candidate_admission_and_authority_preserve_exact_inputs
    let complete = candidate_authority(Ok::<Option<u8>, ()>(Some(7)), Ok::<Option<u8>, ()>(Some(9)), Some(true));
    assert(complete == Ok((Some(7u8), Some(9u8), true)));
}

pub fn check_candidate_shard_rule() {
    let low = candidate_shard(0);
    assert(low == Some(0u16)); // checks candidate_shard_rule with outbox_candidate_client::check_candidate_shard_rule in outbox_candidate::candidate_shard_and_effect_fields_preserve_the_stored_values
    let high = candidate_shard(65_535);
    assert(high == Some(65_535u16));
    let foreign = candidate_shard(65_536);
    assert(foreign is None);
}

pub fn check_candidate_effect_fields_rule(value: &u8) {
    let source = [("a", None), ("b", Some(value))];
    let selected = candidate_effect_fields(source.as_slice());
    proof! { reveal_with_fuel(candidate_effect_prefix, 3); }
    assert(selected@ =~= seq![("b", value)]); // checks candidate_effect_fields_rule with outbox_candidate_client::check_candidate_effect_fields_rule in outbox_candidate::candidate_shard_and_effect_fields_preserve_the_stored_values
}

pub fn check_candidate_sealed_grant_rule(first: RetirementVersion) {
    let incomplete = [Some(first), None];
    let missing = candidate_sealed_grant(incomplete.as_slice());
    assert(missing is None);
    let exact = [Some(first), Some(first)];
    let accepted = candidate_sealed_grant(exact.as_slice());
    assert(accepted == Some(first)); // checks candidate_sealed_grant_rule with outbox_candidate_client::check_candidate_sealed_grant_rule in outbox_candidate::candidate_sealed_grant_requires_every_exact_version
}

}
