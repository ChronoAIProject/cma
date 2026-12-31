use cma_auth::bot_key_rules::*;
use cma_types::{resource_access::ResourceOwner, SubjectId};
use vstd::{
    prelude::*,
    string::StringSliceAdditionalSpecFns,
    utf8::{is_ascii_chars, is_ascii_chars_encode_utf8},
};

verus! {

pub fn check_provider_bot_owner(subject: &SubjectId) {
    let personal_owner = ResourceOwner::Person { subject: SubjectId(subject.0.clone()) };
    let org_owner = ResourceOwner::Organization { subject: SubjectId(subject.0.clone()) };
    let organization = subject.as_str();
    let personal = provider_bot_owner_matches(&personal_owner, Some("personal"), None, Some(false));
    let own = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), Some(true));
    let legacy = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), None);
    let denied = provider_bot_owner_matches(&org_owner, Some("org"), Some(organization), Some(false));
    let absent = provider_bot_owner_matches(&org_owner, Some("org"), None, Some(true));
    let wrong_kind = provider_bot_owner_matches(&org_owner, Some("personal"), Some(organization), Some(true));
    proof {
        reveal_strlit("personal");
        reveal_strlit("org");
    }
    assert(personal && own && legacy && !denied && !absent && !wrong_kind); // checks provider_bot_owner_rule with bot_key_owner_client::check_provider_bot_owner in bot_key_owner::provider_bot_key_preserves_personal_and_organization_provenance
}

pub fn check_exact_provider_organization(owner: &ResourceOwner, observed: &str) {
    let allowed = provider_bot_owner_matches(owner, Some("org"), Some(observed), Some(true));
    assert(allowed ==> (owner matches ResourceOwner::Organization { subject }
        && subject.0@ == observed@));
}


pub fn check_bot_listing(requested: usize, length: usize, total: Option<usize>) {
    let accepted = bot_service_listing(requested, length, total);
    let empty = bot_service_listing(0, 1, Some(1));
    let complete = bot_service_listing(1, 1000, Some(1000));
    let over = bot_service_listing(1, 1001, None);
    let partial = bot_service_listing(1, 5, Some(6));
    assert((accepted ==> requested > 0 && length <= 1000)
        && !empty && complete && !over && !partial); // checks bot_service_listing_rule with bot_key_owner_client::check_bot_listing in bot_key_owner::bot_service_requires_an_exact_complete_listing
}

pub fn check_bot_match(subject: SubjectId) {
    let owner = ResourceOwner::Person { subject };
    let row = BotServiceView {
        id: "api", slug: Some("service"), active: true, kind: Some("personal"),
        organization: None, allowed: None,
    };
    let id = bot_service_matches(&owner, "api", &row);
    let slug = bot_service_matches(&owner, "service", &row);
    let other = bot_service_matches(&owner, "other", &row);
    proof {
        reveal_strlit("api");
        reveal_strlit("service");
        reveal_strlit("other");
    }
    assert(id && slug && !other); // checks bot_service_matches_rule with bot_key_owner_client::check_bot_match in bot_key_owner::bot_service_requires_an_exact_complete_listing
}

pub fn check_bot_service_selection(owner: &ResourceOwner, requested: &str, rows: &[BotServiceView]) {
    let found = bot_service_selection(owner, requested, rows);
    let absent = bot_service_selection(owner, requested, &[]);
    assert((found matches Some(id) ==>
        exists|i: int| 0 <= i < rows@.len() && #[trigger] rows@[i].id@ == id@
            && rows@[i].active) && absent is None); // checks bot_service_selection_rule with bot_key_owner_client::check_bot_service_selection in bot_key_owner::bot_service_requires_an_exact_complete_listing
}


pub fn check_grant_id(bytes: &[u8]) {
    let accepted = provider_grant_identifier(bytes);
    let absent = provider_grant_identifier(&[]);
    let zero = provider_grant_identifier(&[b'0', b'_']);
    let nonzero = provider_grant_identifier(&[b'0', b'F']);
    assert((accepted ==> bytes@.len() > 0) && !absent && !zero && nonzero); // checks provider_grant_identifier_rule with bot_key_owner_client::check_grant_id in bot_key_owner::normalized_provider_ids_require_nonzero_hex_and_unique_text
}

pub fn check_grant_duplicate(id: &str, observed: &str) {
    let allowed = provider_grant_id_unseen(id, &[observed]);
    let first = provider_grant_id_unseen("original", &[]);
    let duplicate = provider_grant_id_unseen("original", &["original"]);
    let distinct = provider_grant_id_unseen("original", &["other"]);
    proof {
        reveal_strlit("original");
        reveal_strlit("other");
    }
    assert((allowed <==> id@ != observed@) && first && !duplicate && distinct); // checks provider_grant_id_unseen_rule with bot_key_owner_client::check_grant_duplicate in bot_key_owner::normalized_provider_ids_require_nonzero_hex_and_unique_text
}


pub fn check_issued_key_metadata(id: &str, value: &str, scopes: &str) {
    let accepted = issued_key_metadata(id, value, scopes, 1);
    let valid = issued_key_metadata("key-1", "secret", "proxy read", 1);
    let wrong_scope = issued_key_metadata("key-1", "secret", "read proxy", 1);
    let zero = issued_key_metadata("key-1", "secret", "proxy read", 0);
    let blank = issued_key_metadata("key-1", "", "proxy read", 1);
    proof {
        reveal_strlit("key-1");
        reveal_strlit("secret");
        reveal_strlit("proxy read");
        reveal_strlit("read proxy");
        reveal_strlit("");
        assert("secret"@[0] == 's');
        assert(!"secret"@[0].is_whitespace());
        assert("key-1"@ =~= seq!['k', 'e', 'y', '-', '1']);
        assert(is_ascii_chars("key-1"@));
        is_ascii_chars_encode_utf8("key-1"@);
        assert("key-1".spec_bytes() =~= seq![107u8, 101, 121, 45, 49]);
    }
    assert((accepted ==> scopes@ == "proxy read"@) && valid && !wrong_scope && !zero && !blank); // checks issued_key_metadata_rule with bot_key_owner_client::check_issued_key_metadata in bot_key_owner::provider_key_requires_exact_revision_scope_and_ids
}

pub fn check_issued_ids(expected: &str, returned: &str) {
    let observed = issued_grant_ids_match(Some(&[expected]), Some(&[returned]));
    let left_absent = issued_grant_ids_match(None, Some(&[]));
    let right_absent = issued_grant_ids_match(Some(&[]), None);
    let empty = issued_grant_ids_match(Some(&[]), Some(&[]));
    let other = issued_grant_ids_match(Some(&["a"]), Some(&["b"]));
    proof {
        reveal_strlit("a");
        reveal_strlit("b");
    }
    assert((observed <==> expected@ == returned@) && !left_absent && !right_absent && empty && !other); // checks issued_grant_ids_rule with bot_key_owner_client::check_issued_ids in bot_key_owner::provider_key_requires_exact_revision_scope_and_ids
}

pub fn check_issued_flags(service: bool, nodes: bool, automatic: bool) {
    let accepted = issued_grant_is_bounded(service, nodes, automatic);
    let exact = issued_grant_is_bounded(false, false, false);
    let broad_service = issued_grant_is_bounded(true, false, false);
    let broad_node = issued_grant_is_bounded(false, true, false);
    let broad_auto = issued_grant_is_bounded(false, false, true);
    assert((accepted ==> !service && !nodes && !automatic)
        && exact && !broad_service && !broad_node && !broad_auto); // checks issued_grant_flags_rule with bot_key_owner_client::check_issued_flags in bot_key_owner::provider_key_requires_exact_revision_scope_and_ids
}

pub fn check_grant_digest_fields(scopes: &str, services: &[&str], nodes: &[&str]) {
    let fields = provider_grant_digest_fields(scopes, services, nodes, true, false);
    assert(fields.scopes@ == scopes@ && fields.id_lists@[0]@ == services@
        && fields.id_lists@[1]@ == nodes@ && fields.flags@[0] == 1
        && fields.flags@[1] == 0); // checks provider_grant_digest_fields_rule with bot_key_owner_client::check_grant_digest_fields in bot_key_owner::fingerprint_has_original_grant_order
}


pub fn check_approval_service_grant(nodes: &[String]) {
    let other = ApprovalService {
        id: "other", owner_id: "org", owner_kind: "organization", automatic: false, route_nodes: None,
    };
    let first = ApprovalService {
        id: "service", owner_id: "org", owner_kind: "personal", automatic: true, route_nodes: Some(nodes),
    };
    let later = ApprovalService {
        id: "service", owner_id: "org", owner_kind: "organization", automatic: false, route_nodes: None,
    };
    let rows = [other, first, later];
    let found = approval_service_grant("service", "org", "organization", &rows);
    let missing = approval_service_grant("missing", "org", "organization", &rows);
    proof {
        reveal_strlit("org");
        reveal_strlit("other");
        reveal_strlit("service");
        reveal_strlit("personal");
        reveal_strlit("organization");
        reveal_strlit("missing");
    }
    assert(missing is None && (found matches Some(grant)
        && !grant.owned && grant.automatic && grant.nodes@ == nodes@)); // checks approval_service_grant_rule with bot_key_owner_client::check_approval_service_grant in bot_key_owner::approval_scope_uses_the_first_matching_connection_and_exact_nodes
}

pub fn check_approval_key_coverage() {
    let limits = ApprovalKeyLimits {
        service_ids: &[], node_ids: &[], all_services: true, all_nodes: false, auto_connected: false,
    };
    let owned = ApprovalGrant { owned: true, automatic: false, nodes: &[] };
    let foreign = ApprovalGrant { owned: false, automatic: false, nodes: &[] };
    let accepted = approval_key_covers(&limits, "service", &owned);
    let refused = approval_key_covers(&limits, "service", &foreign);
    assert(accepted && !refused); // checks approval_key_coverage_rule with bot_key_owner_client::check_approval_key_coverage in bot_key_owner::approval_scope_uses_the_first_matching_connection_and_exact_nodes
}


pub fn check_scope_ids(ids: &[String]) {
    let observed = exact_scope_id_list_allowed(ids);
    let empty = exact_scope_id_list_allowed(&[]);
    assert((observed ==> ids@.len() <= 1000) && empty); // checks exact_scope_id_list_rule with bot_key_owner_client::check_scope_ids in bot_key_owner::scope_plan_ids_are_bounded_valid_and_unique
}

pub fn check_scope_id_count(rows: usize, distinct: usize) {
    let allowed = exact_scope_id_count(rows, distinct);
    let unique = exact_scope_id_count(2, 2);
    let repeated = exact_scope_id_count(2, 1);
    assert((allowed <==> rows == distinct) && unique && !repeated); // checks exact_scope_id_count_rule with bot_key_owner_client::check_scope_id_count in bot_key_owner::scope_plan_ids_are_bounded_valid_and_unique
}

pub fn check_provided_key(key: &[u8]) {
    let accepted = provided_key_allowed(key);
    let empty = provided_key_allowed(&[]);
    let too_short = provided_key_allowed(&[b'n', b'y', b'x', b'_']);
    let shortest = provided_key_allowed(&[
        b'n', b'y', b'x', b'_', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A',
        b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A',
    ]);
    assert((accepted ==> key@.len() >= 20) && shortest && !empty && !too_short); // checks provided_key_rule with bot_key_owner_client::check_provided_key in bot_key_owner::provided_keys_keep_both_namespaces_and_suffix_edges
}

pub fn check_retirement_receipt(operation: &str, owner: &str, digest: &str) {
    let receipt = RetirementReceiptView {
        operation, owner, digest, id: "receipt", revision: 1, revoked: false, key: None,
    };
    let accepted = retirement_receipt_matches(&receipt, operation, owner, digest);
    let mismatch = retirement_receipt_matches(&receipt, "other", owner, digest);
    proof {
        reveal_strlit("receipt");
        reveal_strlit("other");
        assert("receipt"@ =~= seq!['r', 'e', 'c', 'e', 'i', 'p', 't']);
        assert(is_ascii_chars("receipt"@));
        is_ascii_chars_encode_utf8("receipt"@);
        assert("receipt".spec_bytes() =~= seq![114u8, 101, 99, 101, 105, 112, 116]);
    }
    assert(accepted && (operation@ != "other"@ ==> !mismatch)); // checks retirement_receipt_rule with bot_key_owner_client::check_retirement_receipt in bot_key_owner::retirement_binds_operation_owner_request_and_terminal_state
}


pub fn check_approving_key_identity(id: &str) {
    let key = ApprovingKeyView {
        id, source: Some((1, Some("personal"))), purpose: "general",
        active: true, revision: 1, scopes: &["read", "proxy"],
    };
    let valid = approving_key_identity(&key, id);
    let extra = ApprovingKeyView { source: Some((2, Some("personal"))), ..key };
    let extra_allowed = approving_key_identity(&extra, id);
    proof {
        reveal_strlit("personal");
        reveal_strlit("general");
        reveal_strlit("proxy");
        reveal_strlit("read");
    }
    assert(valid && !extra_allowed); // checks approving_key_identity_rule with bot_key_owner_client::check_approving_key_identity in bot_key_owner::approval_readback_requires_a_current_exact_personal_key
}

pub fn check_approving_key_expiry(remaining: Option<Option<u128>>) {
    let live = approving_key_expiry(remaining);
    let absent = approving_key_expiry(None);
    let invalid = approving_key_expiry(Some(None));
    let exactly_now = approving_key_expiry(Some(Some(0)));
    let future = approving_key_expiry(Some(Some(1)));
    assert((live ==> remaining != Some(Some(0))) && absent && !invalid && !exactly_now && future); // checks approving_key_expiry_rule with bot_key_owner_client::check_approving_key_expiry in bot_key_owner::approval_readback_requires_a_current_exact_personal_key
}

}
