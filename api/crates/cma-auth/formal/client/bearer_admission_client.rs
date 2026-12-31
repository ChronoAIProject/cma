use cma_auth::credential_claims::{
    bearer_decode_plan, bearer_header_is_valid, bearer_metadata_allowed, credential_parts,
    request_proof_type, BearerDecodePlan, BearerPurpose, JwtClaims, ParsedBearer, TokenType,
    bearer_flight_domain, bearer_flight_plan, bearer_may_poll_locally, bearer_poll_receipt,
    bearer_receipt_key_matches, BearerPollReceipt, BearerUse,
    command_receipt_candidate, has_two_credential_dots, scope_receipt_publication, verification_remaining,
};
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn check_bearer_header(value: &[u8], duplicate: bool) {
    let accepted = bearer_header_is_valid(value, duplicate);
    let exact = bearer_header_is_valid(&[b'b', b'E', b'a', b'R', b'e', b'R', b' ', b'~'], false);
    let repeated = bearer_header_is_valid(&[b'B', b'e', b'a', b'r', b'e', b'r', b' ', b't', b'o', b'k', b'e', b'n'], true);
    let empty = bearer_header_is_valid(&[b'B', b'e', b'a', b'r', b'e', b'r', b' '], false);
    let double_space = bearer_header_is_valid(&[b'B', b'e', b'a', b'r', b'e', b'r', b' ', b' ', b't', b'o', b'k', b'e', b'n'], false);
    let bad_scheme = bearer_header_is_valid(&[b'K', b'e', b'y', b' ', b't', b'o', b'k', b'e', b'n'], false);
    let obs_text = bearer_header_is_valid(&[66, 101, 97, 114, 101, 114, 32, 128], false);
    assert((accepted ==> !duplicate && value@.len() >= 8
        && value@[6] == b' '
        && forall|i: int| 7 <= i < value@.len() ==> 33 <= #[trigger] value@[i] <= 126)
        && exact && !repeated && !empty && !double_space && !bad_scheme && !obs_text); // checks bearer_header_rule with bearer_admission_client::check_bearer_header in bearer_admission::header_requires_exact_bearer_scheme_and_visible_credential
}

pub fn check_request_proof_type(value: Option<&str>) {
    let result = request_proof_type(value);
    let exact = request_proof_type(Some("nyxid-resource-request+jwt"));
    let near = request_proof_type(Some("nyxid-resource-request"));
    let absent = request_proof_type(None);
    proof {
        reveal_strlit("nyxid-resource-request+jwt");
        reveal_strlit("nyxid-resource-request");
    }
    assert((result ==> (value matches Some(label) && label@ == "nyxid-resource-request+jwt"@))
        && exact && !near && !absent); // checks request_proof_type_rule with bearer_admission_client::check_request_proof_type in bearer_admission::request_proof_requires_the_full_provider_label
}

pub fn check_credential_parts(bytes: &[u8]) {
    let result = credential_parts(bytes);
    let pair = [b'.', b'.'];
    assert(pair@ =~= seq![b'.', b'.']);
    assert(has_two_credential_dots(pair@, 0, 1));
    let exact = credential_parts(&pair);
    let missing = credential_parts(&[]);
    assert((result matches Some((first, second)) ==> first < second < bytes@.len()
        && bytes@[first as int] == b'.' && bytes@[second as int] == b'.')
        && exact == Some((0usize, 1usize)) && missing is None); // checks credential_parts_rule with bearer_admission_client::check_credential_parts in bearer_admission::compact_token_requires_two_exact_dot_positions
}


pub fn check_bearer_plan(token: &str) {
    let observed = bearer_decode_plan(BearerPurpose::IndependentCommand, token);
    let key = bearer_decode_plan(BearerPurpose::IndependentCommand, "nyxid_ag_key");
    let legacy = bearer_decode_plan(BearerPurpose::IndependentCommand, "nyx_key");
    let personal_key = bearer_decode_plan(BearerPurpose::Personal, "nyxid_ag_key");
    let opaque = bearer_decode_plan(BearerPurpose::IndependentCommand, "opaque");
    proof {
        reveal_strlit("nyxid_ag_key");
        reveal_strlit("nyx_key");
        reveal_strlit("opaque");
        use vstd::utf8::{is_ascii_chars, is_ascii_chars_encode_utf8};
        assert(is_ascii_chars("nyxid_ag_key"@));
        assert(is_ascii_chars("nyx_key"@));
        assert(is_ascii_chars("opaque"@));
        is_ascii_chars_encode_utf8("nyxid_ag_key"@);
        is_ascii_chars_encode_utf8("nyx_key"@);
        is_ascii_chars_encode_utf8("opaque"@);
        assert("nyxid_ag_key".spec_bytes() =~= seq![110u8, 121, 120, 105, 100, 95, 97, 103, 95, 107, 101, 121]);
        assert("nyx_key".spec_bytes() =~= seq![110u8, 121, 120, 95, 107, 101, 121]);
        assert("opaque".spec_bytes() =~= seq![111u8, 112, 97, 113, 117, 101]);
    }
    assert((observed is Refuse <==> token.spec_bytes().len() > 65536)
        && key is AgentKey && legacy is AgentKey && personal_key is Inspect && opaque is Inspect); // checks bearer_decode_plan_rule with bearer_admission_client::check_bearer_plan in bearer_admission::bearer_preparse_routes_only_bounded_agent_keys
}

pub fn check_metadata_policy() {
    let opaque = ParsedBearer::Opaque;
    let unreadable = ParsedBearer::UnreadableClaims;
    let proof = ParsedBearer::RequestProof;
    let session = ParsedBearer::Claims(JwtClaims { token_type: TokenType::Access, restricted: 0 });
    let service = ParsedBearer::Claims(JwtClaims { token_type: TokenType::Access, restricted: 256 });
    let ambient_opaque = bearer_metadata_allowed(BearerPurpose::Ambient, &opaque);
    let personal_opaque = bearer_metadata_allowed(BearerPurpose::Personal, &opaque);
    let command_opaque = bearer_metadata_allowed(BearerPurpose::IndependentCommand, &opaque);
    let ambient_unreadable = bearer_metadata_allowed(BearerPurpose::Ambient, &unreadable);
    let personal_unreadable = bearer_metadata_allowed(BearerPurpose::Personal, &unreadable);
    let ambient_proof = bearer_metadata_allowed(BearerPurpose::Ambient, &proof);
    let ambient_service = bearer_metadata_allowed(BearerPurpose::Ambient, &service);
    let personal_service = bearer_metadata_allowed(BearerPurpose::Personal, &service);
    let command = bearer_metadata_allowed(BearerPurpose::IndependentCommand, &session);
    assert(ambient_opaque && personal_opaque && !command_opaque
        && ambient_unreadable && !personal_unreadable && !ambient_proof
        && ambient_service && !personal_service && command); // checks bearer_metadata_rule with bearer_admission_client::check_metadata_policy in bearer_admission::metadata_policy_keeps_each_authority_distinct
}


pub fn check_flight_domain(usage: BearerUse) {
    let domain = bearer_flight_domain(usage);
    let profile = bearer_flight_domain(BearerUse::Profile);
    let request = bearer_flight_domain(BearerUse::Request);
    proof {
        reveal_strlit("independent-bearer-profile-verification");
        reveal_strlit("independent-bearer-verification");
    }
    assert((usage is Profile <==> domain@ == "independent-bearer-profile-verification"@)
        && profile@ == "independent-bearer-profile-verification"@
        && request@ == "independent-bearer-verification"@); // checks bearer_flight_domain_rule with bearer_admission_client::check_flight_domain in bearer_admission::verification_uses_the_same_domain_and_budget
}

pub fn check_flight_plan(usage: BearerUse, need_profile: bool, budget: u128, full: u128) {
    let plan = bearer_flight_plan(usage, need_profile, budget, full);
    let request = bearer_flight_plan(BearerUse::Request, false, 5, 5);
    let short = bearer_flight_plan(BearerUse::Request, true, 4, 5);
    let submission = bearer_flight_plan(BearerUse::Submission, false, 5, 5);
    assert((plan.reuse_caller_start <==> usage is Request && budget == full)
        && !request.paced && request.reuse_caller_start && !request.two_checks
        && short.two_checks && !short.reuse_caller_start
        && submission.paced && submission.signal_submission && submission.two_checks
        && !submission.reuse_caller_start); // checks bearer_flight_plan_rule with bearer_admission_client::check_flight_plan in bearer_admission::verification_uses_the_same_domain_and_budget
}

pub fn check_poll_reuse(usage: BearerUse) {
    let selected = bearer_may_poll_locally(usage);
    let poll = bearer_may_poll_locally(BearerUse::Poll);
    let request = bearer_may_poll_locally(BearerUse::Request);
    assert((selected <==> usage is Poll) && poll && !request); // checks bearer_poll_reuse_rule with bearer_admission_client::check_poll_reuse in bearer_admission::poll_receipts_require_the_live_leader_and_actual_key
}

pub fn check_poll_receipt(metadata: bool, role: &str, usage: BearerUse) {
    let selected = bearer_poll_receipt(metadata, role, usage);
    let leader = bearer_poll_receipt(false, "led", BearerUse::Request);
    let profile = bearer_poll_receipt(false, "led", BearerUse::Profile);
    let waiter = bearer_poll_receipt(false, "shared", BearerUse::Request);
    let with_metadata = bearer_poll_receipt(true, "led", BearerUse::Profile);
    proof {
        reveal_strlit("led");
        reveal_strlit("shared");
    }
    assert((selected is PublishWithReadKey <==> !metadata && role@ == "led"@ && usage is Profile)
        && leader is PublishWithCurrentKey && profile is PublishWithReadKey
        && waiter is Leave && with_metadata is Leave); // checks bearer_poll_receipt_rule with bearer_admission_client::check_poll_receipt in bearer_admission::poll_receipts_require_the_live_leader_and_actual_key
}

pub fn check_receipt_key(a: &[u8; 32], b: &[u8; 32]) {
    let same = bearer_receipt_key_matches(a, b);
    let zeros = [0u8; 32];
    let bytes = [1u8; 32];
    let accepted = bearer_receipt_key_matches(&zeros, &zeros);
    let refused = bearer_receipt_key_matches(&zeros, &bytes);
    assert(zeros@[0] == 0);
    assert(bytes@[0] == 1);
    assert((same <==> a@ =~= b@) && accepted && !refused); // checks bearer_receipt_key_rule with bearer_admission_client::check_receipt_key in bearer_admission::poll_receipts_require_the_live_leader_and_actual_key
}


pub fn check_command_receipt(selected: &[u8; 32], observed: Option<&[u8; 32]>) {
    let matched = command_receipt_candidate(selected, observed);
    let expected = [7u8; 32];
    let other = [1u8; 32];
    let absent = command_receipt_candidate(&expected, None);
    let exact = command_receipt_candidate(&expected, Some(&expected));
    let mismatch = command_receipt_candidate(&expected, Some(&other));
    assert(expected@[0] == 7);
    assert(other@[0] == 1);
    assert((matched <==> (observed matches Some(key) && selected@ =~= key@))
        && exact && !absent && !mismatch); // checks command_receipt_candidate_rule with bearer_admission_client::check_command_receipt in bearer_admission::command_scope_releases_only_current_receipts
}

pub fn check_receipt_scope(evidence: Vec<u64>, output: u64, failure: Option<usize>) {
    let ghost original = evidence@;
    let released = scope_receipt_publication(output, evidence, failure);
    let clean = scope_receipt_publication(7u64, vec![13u64, 17u64], None);
    let stale = scope_receipt_publication(7u64, vec![13u64, 17u64], Some(0));
    assert((released.publish <==> failure is None) && released.value == output && released.receipts@ =~= original
        && clean.publish && clean.value == 7 && clean.receipts@ =~= seq![13u64, 17u64]
        && !stale.publish && stale.value == 7 && stale.receipts@ =~= seq![13u64, 17u64]); // checks receipt_scope_publication_rule with bearer_admission_client::check_receipt_scope in bearer_admission::command_scope_releases_only_current_receipts
}

pub fn check_verification_remaining<T, E>(observed: Option<Result<T, E>>) {
    let ghost original = observed;
    let selected = verification_remaining(observed);
    let unbounded = verification_remaining::<u64, u64>(None);
    let on_boundary = verification_remaining::<u64, u64>(Some(Ok(0)));
    let expired = verification_remaining::<u64, u64>(Some(Err(7)));
    assert((selected is Err <==> original matches Some(Err(_)))
        && (selected matches Ok(Some(remaining)) ==> original matches Some(Ok(value)) && value == remaining)
        && (selected matches Err(error) ==> original == Some(Err(error)))
        && unbounded == Ok(None) && on_boundary == Ok(Some(0)) && expired == Err(7)); // checks verification_remaining_rule with bearer_admission_client::check_verification_remaining in bearer_admission::verification_deadline_preserves_the_clock_observation
}

}
