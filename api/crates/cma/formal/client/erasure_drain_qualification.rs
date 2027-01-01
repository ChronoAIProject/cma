use cma::store::account_erasure::drain_qualification::*;
use vstd::prelude::*;

verus! {

pub fn a_drain_digest_checks_the_last_byte() {
    let zero = [0u8; 32];
    let last = [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    assert(last@[31] == 1);
    let absent = has_drain_evidence(&zero);
    let present = has_drain_evidence(&last);
    assert(!absent && present); // checks nonzero_drain_digest_rule with a_drain_digest_checks_the_last_byte in drain_digest_cannot_be_zero
}

pub fn a_live_drain_lifetime_has_two_inclusive_edges() {
    let zero = live_lifetime_admitted(0);
    let first = live_lifetime_admitted(1);
    let last = live_lifetime_admitted(3600);
    let over = live_lifetime_admitted(3601);
    assert(!zero && first && last && !over); // checks live_drain_lifetime_rule with a_live_drain_lifetime_has_two_inclusive_edges in drain_live_lifetime_accepts_the_inclusive_limit
}

pub fn a_base_drain_requires_evidence_before_limits() {
    let zero = [0u8; 32];
    let valid = [1u8; 32];
    assert(valid@[0] == 1);
    let missing = TransactionDrainQualification::from_verified_limits(zero, 0, 86_401);
    let lifetime = TransactionDrainQualification::from_verified_limits(valid, 0, 86_401);
    let finality = TransactionDrainQualification::from_verified_limits(valid, 60, 59);
    let exact = TransactionDrainQualification::from_verified_limits(valid, 1, 1);
    assert(missing == Err(DrainQualificationError::Required) // checks drain_limits_rule with a_base_drain_requires_evidence_before_limits in drain_base_limits_refuse_in_order
        && lifetime == Err(DrainQualificationError::QualifiedLifetime)
        && finality == Err(DrainQualificationError::QualifiedFinality)
        && exact.is_ok() && drain_identity(exact->Ok_0) == (valid@, 1u64, 1u64)
        && drain_execution(exact->Ok_0).is_none() && drain_sandbox(exact->Ok_0).is_none());
}

pub fn execution_receipt_leaves_sandbox_authority_unchanged(before: TransactionDrainQualification) {
    let absent = [0u8; 32];
    let new = [2u8; 32];
    assert(new@[0] == 2);
    let refused = before.with_execution_erasure(absent);
    let qualified = before.with_execution_erasure(new);
    assert(refused == Err(DrainQualificationError::ExecutionEvidenceRequired) // checks execution_evidence_rule with execution_receipt_leaves_sandbox_authority_unchanged in drain_optional_authorities_are_independent
        && qualified.is_ok()
        && drain_identity(qualified->Ok_0) == drain_identity(before)
        && drain_execution(qualified->Ok_0) == Some(new)
        && drain_sandbox(qualified->Ok_0) == drain_sandbox(before));
}

pub fn sandbox_receipt_leaves_execution_authority_unchanged(before: TransactionDrainQualification) {
    let absent = [0u8; 32];
    let new = [3u8; 32];
    assert(new@[0] == 3);
    let refused = before.with_sandbox_claims(absent);
    let qualified = before.with_sandbox_claims(new);
    assert(refused == Err(DrainQualificationError::SandboxEvidenceRequired) // checks sandbox_evidence_rule with sandbox_receipt_leaves_execution_authority_unchanged in drain_optional_authorities_are_independent
        && qualified.is_ok()
        && drain_identity(qualified->Ok_0) == drain_identity(before)
        && drain_sandbox(qualified->Ok_0) == Some(new)
        && drain_execution(qualified->Ok_0) == drain_execution(before));
}

pub fn only_execution_evidence_enables_execution_erasure(before: TransactionDrainQualification) {
    let actual = before.allows_execution_erasure();
    let digest = [1u8; 32];
    assert(digest@[0] == 1);
    let base_result = TransactionDrainQualification::from_verified_limits(digest, 60, 120);
    assert(base_result.is_ok());
    let Ok(base) = base_result else { return; };
    let execution_result = base.with_execution_erasure(digest);
    assert(execution_result.is_ok());
    let Ok(execution) = execution_result else { return; };
    let absent = base.allows_execution_erasure();
    let present = execution.allows_execution_erasure();
    assert(actual == drain_execution(before).is_some() && !absent && present); // checks execution_authority_rule with only_execution_evidence_enables_execution_erasure in drain_optional_authorities_are_independent
}

pub fn only_sandbox_evidence_enables_sandbox_claims(before: TransactionDrainQualification) {
    let actual = before.allows_sandbox_claims();
    let digest = [1u8; 32];
    assert(digest@[0] == 1);
    let base_result = TransactionDrainQualification::from_verified_limits(digest, 60, 120);
    assert(base_result.is_ok());
    let Ok(base) = base_result else { return; };
    let sandbox_result = base.with_sandbox_claims(digest);
    assert(sandbox_result.is_ok());
    let Ok(sandbox) = sandbox_result else { return; };
    let absent = base.allows_sandbox_claims();
    let present = sandbox.allows_sandbox_claims();
    assert(actual == drain_sandbox(before).is_some() && !absent && present); // checks sandbox_authority_rule with only_sandbox_evidence_enables_sandbox_claims in drain_optional_authorities_are_independent
}

pub fn a_live_drain_returns_the_larger_bound() {
    let digest = [1u8; 32];
    assert(digest@[0] == 1);
    let result = TransactionDrainQualification::from_verified_limits(digest, 60, 120);
    assert(result.is_ok());
    let Ok(qualification) = result else { return; };
    let above = qualification.seconds(Some(61), 86_401);
    let inclusive = qualification.seconds(Some(60), 240);
    let earlier = qualification.seconds(None, 0);
    let minimum = qualification.seconds(None, 86_401);
    assert(above == Err(DrainQualificationError::ObservedLifetime(60)) // checks drain_seconds_rule with a_live_drain_returns_the_larger_bound in drain_duration_checks_live_bound_before_minimum
        && inclusive == Ok(240) && earlier == Ok(120)
        && minimum == Err(DrainQualificationError::MinimumDrain));
}

pub fn a_drain_minimum_precedes_missing_qualification(available: TransactionDrainQualification) {
    let early = admit_configured_drain(None, 86_401);
    let required = admit_configured_drain(None, 86_400);
    let exact = admit_configured_drain(Some(available), 86_400);
    assert(early == Err(DrainQualificationError::MinimumDrain) // checks configured_drain_rule with a_drain_minimum_precedes_missing_qualification in drain_configuration_checks_minimum_before_authority
        && required == Err(DrainQualificationError::Required) && exact == Ok(available));
}

pub fn only_mongodb_admin_denial_can_omit_lifetime() {
    let absent = allow_unobserved_lifetime(None);
    let denied = allow_unobserved_lifetime(Some(13));
    let other = allow_unobserved_lifetime(Some(14));
    assert(!absent && denied && !other); // checks drain_lifetime_absence_rule with only_mongodb_admin_denial_can_omit_lifetime in drain_lifetime_absence_requires_admin_denial
}

pub fn a_drain_record_binds_database_and_prioritizes_execution() {
    let digest = [1u8; 32];
    let execution = [2u8; 32];
    let sandbox = [3u8; 32];
    assert(digest@[0] == 1 && execution@[0] == 2 && sandbox@[0] == 3);
    let bad_database = qualify_drain_record(DrainRecordEvidence {
        deployment: "deploy", database: "other", cohort: "deploy/db",
        digest: Some(digest), lifetime: 60, finality: 120,
        execution: OptionalDrainEvidence::Absent, sandbox: OptionalDrainEvidence::Absent,
    }, "deploy", "db", "deploy/db");
    let bad_execution = qualify_drain_record(DrainRecordEvidence {
        deployment: "deploy", database: "db", cohort: "deploy/db",
        digest: Some(digest), lifetime: 60, finality: 120,
        execution: OptionalDrainEvidence::Malformed, sandbox: OptionalDrainEvidence::Malformed,
    }, "deploy", "db", "deploy/db");
    let allowed = qualify_drain_record(DrainRecordEvidence {
        deployment: "deploy", database: "db", cohort: "deploy/db",
        digest: Some(digest), lifetime: 60, finality: 120,
        execution: OptionalDrainEvidence::Decoded(execution), sandbox: OptionalDrainEvidence::Decoded(sandbox),
    }, "deploy", "db", "deploy/db");
    assert(bad_database == Err(DrainQualificationError::Required) // checks drain_record_rule with a_drain_record_binds_database_and_prioritizes_execution in qualification_record_binds_every_authority_in_order
        && bad_execution == Err(DrainQualificationError::ExecutionEvidenceRequired)
        && allowed.is_ok()
        && drain_identity(allowed->Ok_0) == (digest@, 60u64, 120u64)
        && drain_execution(allowed->Ok_0) == Some(execution)
        && drain_sandbox(allowed->Ok_0) == Some(sandbox));
}

pub fn absent_and_malformed_optional_drain_evidence_are_distinct() {
    let digest = [3u8; 32];
    let absent = observe_optional_drain_evidence(false, None);
    let malformed = observe_optional_drain_evidence(true, None);
    let decoded = observe_optional_drain_evidence(true, Some(digest));
    assert(absent is Absent && malformed is Malformed // checks optional_drain_evidence_rule with absent_and_malformed_optional_drain_evidence_are_distinct in qualification_record_binds_every_authority_in_order
        && (match decoded { OptionalDrainEvidence::Decoded(bytes) => bytes == digest, _ => false }));
}


pub fn drain_refusal_keeps_observed_lifetime_and_its_parameter(cap: u64) {
    let missing = DrainQualificationError::Required.refusal();
    let observed = DrainQualificationError::ObservedLifetime(cap).refusal();
    let finality = DrainQualificationError::QualifiedFinality.refusal();
    assert(missing is QualificationRequired // checks drain_refusal_rule with drain_refusal_keeps_observed_lifetime_and_its_parameter in drain_refusal_preserves_legacy_parameter_and_cap
        && (match observed {
            DrainRefusal::Invalid { parameter, maximum_seconds } =>
                parameter@ == "transactionLifetimeLimitSeconds"@ && maximum_seconds == cap,
            _ => false,
        })
        && (match finality {
            DrainRefusal::Invalid { parameter, maximum_seconds } =>
                parameter@ == "qualified transaction finality"@ && maximum_seconds == 86_400,
            _ => false,
        }));
}

pub fn drain_hex_digits_keep_their_exact_value() {
    let nine = drain_hex_digit(57);
    let fifteen = drain_hex_digit(102);
    let upper = drain_hex_digit(65);
    assert(nine == Some(9) && fifteen == Some(15) && upper.is_none()); // checks drain_hex_digit_rule with drain_hex_digits_keep_their_exact_value in store::account_erasure::qualification_record::tests::only_a_lowercase_sha256_is_evidence
}

pub fn drain_hex_decoder_observes_both_nibbles_of_the_last_byte(input: &[u8])
    requires input@.len() == 64, input@[62] == 97, input@[63] == 102,
        forall|i: int| 0 <= i < 62 ==> input@[i] == 48,
{
    let decoded = decode_drain_hex(input);
    let short = decode_drain_hex(&[48]);
    proof! {
        assert forall|i: int| 0 <= i < 64 implies #[trigger] drain_hex_value(input@[i]).is_some() by {
            if i < 62 { assert(input@[i] == 48); }
        }
    }
    assert((decoded matches Some(bytes) && drain_hex_pair(input@, 31, bytes@[31]) && bytes@[31] == 175) && short.is_none()); // checks drain_hex_decode_rule with drain_hex_decoder_observes_both_nibbles_of_the_last_byte in store::account_erasure::qualification_record::tests::only_a_lowercase_sha256_is_evidence
}

pub fn worker_requires_the_fresh_lifetime_and_returns_its_qualified_bound() {
    let digest = [1u8; 32];
    assert(digest@[0] == 1);
    let result = TransactionDrainQualification::from_verified_limits(digest, 60, 120);
    assert(result.is_ok());
    let Ok(qualification) = result else { return; };
    let missing = worker_drain_bound(qualification, None, 86_401);
    let above = worker_drain_bound(qualification, Some(61), 120);
    let observed = worker_drain_bound(qualification, Some(60), 240);
    assert(missing == Err("transaction_lifetime_unobservable") && above == Err("transaction_lifetime_exceeds_qualification") && observed == Ok(240u64)); // checks worker_drain_bound_rule with worker_requires_the_fresh_lifetime_and_returns_its_qualified_bound in store::account_erasure::drain_qualification_tests::worker_requires_a_fresh_qualified_lifetime
}

}
