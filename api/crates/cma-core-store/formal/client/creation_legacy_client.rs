use cma_core_store::creation_evidence::{creation_sandbox_id, RetainedReceipt};
use cma_core_store::creation_legacy::rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn stored<'a>(claim: &'a str, fingerprint: &'a [u8], receipt: RetainedReceipt<'a>, live: Option<bool>) -> (row: ClaimFacts<'a>)
    ensures row.claim == StoredClaim::Text(claim), row.fingerprint == Some(fingerprint), row.oversize == Some(false), row.receipt == receipt, row.live == live,
{
    ClaimFacts { claim: StoredClaim::Text(claim), fingerprint: Some(fingerprint), oversize: Some(false), receipt, live }
}

pub fn check_legacy_source() {
    let held = legacy_source(LegacyOperation::Sandbox, true);
    let off = legacy_source(LegacyOperation::Sandbox, false);
    let agent = legacy_source(LegacyOperation::AgentBootstrap, false);
    assert(held is Claim && off is NotCovered && agent is Lifecycle); // checks legacy_source_rule with creation_legacy_client::check_legacy_source in creation_legacy::old_claims_answer_only_while_their_custody_is_on
}

pub fn check_current_row() {
    let current = current_row(Some(1), 1);
    let newer = current_row(Some(2), 1);
    let missing = current_row(None, 1);
    assert(current && !newer && !missing); // checks current_row_rule with creation_legacy_client::check_current_row in creation_legacy::only_the_current_row_version_counts
}

pub fn check_legacy_id(id: &str, short: &str)
    requires exact_legacy_id(id), short.spec_bytes().len() == 31,
{
    let exact = legacy_id(id);
    let cut = legacy_id(short);
    assert(exact && !cut); // checks legacy_id_rule with creation_legacy_client::check_legacy_id in creation_legacy::a_stored_id_has_exactly_32_lowercase_digits
}

pub fn check_hex_digit() {
    let nine = hex_digit(9);
    let ten = hex_digit(10);
    let last = hex_digit(15);
    let none = hex_digit(16);
    assert(nine == 57 && ten == 97 && last == 102 && none == 0); // checks hex_digit_rule with creation_legacy_client::check_hex_digit in creation_legacy::a_fingerprint_matches_only_its_own_digest
}

pub fn check_fingerprint_matches(stored: &[u8], digest: &str, other: &str)
    requires exact_fingerprint(stored@, digest), other.spec_bytes().len() == 64, !byte_spelled(stored@, other.spec_bytes(), 31),
{
    let same = fingerprint_matches(stored, digest);
    let changed = fingerprint_matches(stored, other);
    assert(same && !changed); // checks fingerprint_matches_rule with creation_legacy_client::check_fingerprint_matches in creation_legacy::a_fingerprint_matches_only_its_own_digest
}

pub fn check_claim_answer(id: &str, other: &str, digest: &str, wrong: &str, fingerprint: &[u8], bytes: &[u8])
    requires exact_legacy_id(id), id@ != other@, exact_fingerprint(fingerprint@, digest), !exact_fingerprint(fingerprint@, wrong), bytes@.len() == 9,
{
    let receipt = claim_answer(WireAlgorithm::Sha256, Some(id), digest, stored(id, fingerprint, RetainedReceipt::Generic(bytes), None));
    let live = claim_answer(WireAlgorithm::Sha256, Some(id), digest, stored(id, fingerprint, RetainedReceipt::Absent, Some(true)));
    let ended = claim_answer(WireAlgorithm::Sha256, Some(id), digest, stored(id, fingerprint, RetainedReceipt::Absent, Some(false)));
    let foreign = claim_answer(WireAlgorithm::Sha256, Some(other), digest, stored(id, fingerprint, RetainedReceipt::Generic(bytes), None));
    let changed = claim_answer(WireAlgorithm::Sha256, Some(id), wrong, stored(id, fingerprint, RetainedReceipt::Generic(bytes), None));
    let unnamed = claim_answer(WireAlgorithm::Sha256, None, digest, stored(id, fingerprint, RetainedReceipt::Generic(bytes), None));
    let wire = claim_answer(WireAlgorithm::Nyxid, Some(id), digest, stored(id, fingerprint, RetainedReceipt::Generic(bytes), None));
    let ghost proved = receipt == ClaimAnswer::Receipt(id, bytes) && live is InProgress && ended == ClaimAnswer::Gap(LegacyGap::RecoveryRequired);
    let ghost refused = foreign is Conflict && changed is Conflict && unnamed == ClaimAnswer::Gap(LegacyGap::GenerationAmbiguous) && wire == ClaimAnswer::Gap(LegacyGap::FingerprintUnavailable);
    assert(proved && refused); // checks claim_answer_rule with creation_legacy_client::check_claim_answer in creation_legacy::the_claim_answers_equal_the_original_order
}

pub fn check_receipt_created() {
    let created = receipt_created(201);
    let accepted = receipt_created(200);
    let failed = receipt_created(500);
    assert(created && !accepted && !failed); // checks receipt_created_rule with creation_legacy_client::check_receipt_created in creation_legacy::a_response_proves_only_its_own_created_sandbox
}

pub fn check_created_sandbox_exact(id: &str, invalid: &str, owner: &str, other: &str)
    requires creation_sandbox_id(id, true), creation_sandbox_id(invalid, false), owner@ != other@,
{
    let exact = created_sandbox_exact(id, owner, owner);
    let foreign = created_sandbox_exact(id, other, owner);
    let malformed = created_sandbox_exact(invalid, owner, owner);
    assert(exact && !foreign && !malformed); // checks created_sandbox_exact_rule with creation_legacy_client::check_created_sandbox_exact in creation_legacy::a_response_proves_only_its_own_created_sandbox
}

pub fn check_lifecycle_identity(id: &str, other: &str, short: &str)
    requires exact_legacy_id(id), id@ != other@, short.spec_bytes().len() == 31,
{
    let named = lifecycle_identity(id, Some(id));
    let unnamed = lifecycle_identity(id, None);
    let foreign = lifecycle_identity(id, Some(other));
    let damaged = lifecycle_identity(short, None);
    assert(named is Exact && unnamed is Exact && foreign is Conflict && damaged is Unreadable); // checks lifecycle_identity_rule with creation_legacy_client::check_lifecycle_identity in creation_legacy::an_operation_answers_only_for_its_own_id
}

}
