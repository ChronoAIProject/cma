use cma_auth::account_access_rules::*;
use cma_types::SubjectId;
use vstd::prelude::*;

verus! {

pub fn check_account_key_identity(expiry: Option<u128>, id: &str) {
    let direct = account_key_identity(Some(expiry), false, Some(id), true);
    assert(direct == Some((id, expiry)));
    let bound = account_key_identity(Some(Some(7u128)), true, Some("key"), true);
    assert(bound is None); // checks account_key_identity_rule as access-account_key_identity_rule with check_account_key_identity in account_access::key_identity_preserves_id_and_expiry
    let unbound = account_key_identity(Some(Some(7u128)), false, Some("key"), true);
    assert(unbound == Some(("key", Some(7u128))));
}

pub fn check_account_read_route() {
    let read = account_read_route("GET", "/api/v1/account/deletion", false, true, false);
    let write = account_read_route("POST", "/api/v1/account/deletion", false, true, false);
    let proxied = account_read_route("GET", "/auth/session", true, true, true);
    let no_key = account_read_route("GET", "/auth/session", false, false, true);
    let no_export = account_read_route("GET", "/api/v1/account/privacy-export", false, true, false);
    let export = account_read_route("GET", "/api/v1/account/privacy-export", false, true, true);
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("/api/v1/account/deletion");
        reveal_strlit("/auth/session");
        reveal_strlit("/api/v1/account/privacy-export");
        reveal_strlit("/api/v1/account/privacy-export/agents/{id}/transcript");
        reveal_strlit("/api/v1/account/quota");
        reveal_strlit("/api/v1/account/legal-consent");
        assert(read is Audit && write is Refuse && proxied is Refuse && no_key is Refuse && no_export is Refuse && export is Audit); // checks account_read_route_rule as access-account_read_route_rule with check_account_read_route in account_access::account_read_requires_direct_get_and_export_capability
    }
}

pub fn check_deletion_read_access(method: &str) {
    let owner = deletion_read_access(true, false, method, "/api/v1/account/deletion");
    assert(owner);
    let read = deletion_read_access(false, true, "GET", "/api/v1/account/deletion");
    let write = deletion_read_access(false, true, "POST", "/api/v1/account/deletion");
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        assert(read && !write); // checks deletion_read_access_rule as access-deletion_read_access_rule with check_deletion_read_access in account_access::deletion_key_permits_status_without_write_authority
    }
}

pub fn check_bot_key_route(method: &str, route: &str) {
    let refused = bot_key_route(method, route, false);
    assert(refused is Refuse); // checks bot_key_route_rule as access-bot_key_route_rule with check_bot_key_route in account_access::bot_login_is_attached_only_for_inline_creation
    let head = bot_key_route("HEAD", "/api/v1/bots/{bot_id}", true);
    let create = bot_key_route("POST", "/api/v1/bots", true);
    let other = bot_key_route("POST", "/api/v1/bots/{bot_id}", true);
    proof {
        reveal_strlit("GET");
        reveal_strlit("HEAD");
        reveal_strlit("POST");
        reveal_strlit("/api/v1/bots");
        reveal_strlit("/api/v1/bots/{bot_id}");
        assert(head is ReadLocally && create is AttachLogin && other is VerifyLogin);
    }
}

pub fn check_lookup_subject(expected: &SubjectId, observed: &SubjectId) {
    let same = matches_lookup_subject(expected, expected);
    let observed_match = matches_lookup_subject(expected, observed);
    assert(same && (expected.0@ != observed.0@ ==> !observed_match)); // checks lookup_subject_rule as access-lookup_subject_rule with check_lookup_subject in account_access::lookup_subject_must_match_exactly
}

pub fn check_creation_key_readback(owner: &SubjectId) {
    let read = creation_key_readback(owner, owner, "issued", Some("issued"), true);
    let wrong = creation_key_readback(owner, owner, "issued", Some("different"), true);
    let barred = creation_key_readback(owner, owner, "issued", Some("issued"), false);
    proof {
        reveal_strlit("issued");
        reveal_strlit("different");
        assert(read && !wrong && !barred); // checks creation_key_readback_rule as access-creation_key_readback_rule with check_creation_key_readback in account_access::creation_readback_requires_exact_owner_key_and_scope
    }
}

pub fn check_privacy_export_visible(caller: &SubjectId) {
    let reader = privacy_export_visible(caller, None, Some(caller), false, true, true);
    let erasing = privacy_export_visible(caller, Some(caller), None, true, true, true);
    let neither = privacy_export_visible(caller, None, None, false, true, true);
    assert(reader && !erasing && !neither); // checks privacy_export_visible_rule as access-privacy_export_visible_rule with check_privacy_export_visible in account_access::privacy_export_needs_the_same_live_caller
}

pub fn check_subscription_audit(id: &str) {
    let key = subscription_audit(false, true, Some(id));
    let signed = subscription_audit(true, true, Some(id));
    let owner = subscription_audit(true, false, None);
    let absent = subscription_audit(false, false, None);
    assert(key is Some && key->Some_0.0@ == "agent_key"@ && key->Some_0.1 == Some(id) && signed is Some && signed->Some_0.0@ == "signed_person"@ && signed->Some_0.1 is None && owner is Some && owner->Some_0.0@ == "owner"@ && absent is None); // checks subscription_audit_rule as access-subscription_audit_rule with check_subscription_audit in account_access::subscription_audit_uses_the_scoped_caller
}

pub fn check_optional_expiry() {
    let absent = optional_expiry_live(None);
    let future = optional_expiry_live(Some(Some(1)));
    let deadline = optional_expiry_live(Some(Some(0)));
    let passed = optional_expiry_live(Some(None));
    assert(absent && future && !deadline && !passed); // checks optional_expiry_rule as access-optional_expiry_rule with check_optional_expiry in account_access::optional_credential_expiry_is_strict
}

pub fn check_creation_ceiling() {
    let unrestricted = creation_ceiling_allows(true, None);
    let permitted = creation_ceiling_allows(true, Some(true));
    let refused = creation_ceiling_allows(true, Some(false));
    let expired = creation_ceiling_allows(false, Some(true));
    assert(unrestricted && permitted && !refused && !expired); // checks creation_ceiling_rule as access-creation_ceiling_rule with check_creation_ceiling in account_access::creation_ceiling_cannot_restore_expired_authority
}

pub fn check_lookup_authority() {
    let stored = lookup_authority(true, Some(true));
    let stored_other = lookup_authority(false, Some(true));
    let statement = lookup_authority(true, None);
    let no_person = lookup_authority(false, None);
    let other = lookup_authority(true, Some(false));
    let neither = lookup_authority(false, Some(false));
    assert(stored is StoredOwner && stored_other is StoredOwner && statement is Statement && no_person is Refuse && other is Refuse && neither is Refuse); // checks lookup_authority_rule as access-lookup_authority_rule with check_lookup_authority in account_access::only_the_statement_of_a_person_answers_without_a_stored_sign_in
}

pub fn check_creation_recheck() {
    let accepted = creation_recheck(200, true);
    let conflict = creation_recheck(409, false);
    let redirect = creation_recheck(300, true);
    let refused = creation_recheck(403, true);
    assert(accepted is StandingAndKey && conflict is Standing && redirect is None && refused is None); // checks creation_recheck_rule as access-creation_recheck_rule with check_creation_recheck in account_access::success_and_conflict_recheck_standing_and_the_key
}

pub fn check_approval_scope_refusal() {
    let missing = approval_scope_refusal(true, false, None);
    let conflict = approval_scope_refusal(false, false, Some(409));
    let owner = approval_scope_refusal(false, false, Some(401));
    let retry = approval_scope_refusal(false, false, Some(599));
    let refusal = approval_scope_refusal(false, false, Some(600));
    assert(missing is ConnectionRequired && conflict is ConnectionRequired && owner is OwnerRequired && retry is Unavailable && refusal is Forbidden); // checks approval_scope_refusal_rule as access-approval_scope_refusal_rule with check_approval_scope_refusal in account_access::approval_scope_refusals_preserve_exact_status_and_priority
}

pub fn check_bot_scope_outcome() {
    let allow = bot_scope_outcome(Some(Ok(())));
    let refuse = bot_scope_outcome(Some(Err(false)));
    let unavailable = bot_scope_outcome(Some(Err(true)));
    let timed_out = bot_scope_outcome(None);
    assert(allow is Allow && refuse is Forbidden && unavailable is Unavailable && timed_out is Unavailable); // checks bot_scope_outcome_rule as access-bot_scope_outcome_rule with check_bot_scope_outcome in account_access::bot_scope_timeout_and_unavailability_are_retryable
}

pub fn check_owner_link_key_route() {
    let status = owner_link_key_route("GET", "/auth/service-authorization");
    let link = owner_link_key_route("POST", "/auth/service-authorization/start");
    let page = owner_link_key_route("GET", "/auth/service-authorization/start");
    let write = owner_link_key_route("POST", "/auth/service-authorization");
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("/auth/service-authorization");
        reveal_strlit("/auth/service-authorization/start");
        assert("GET"@.len() == 3 && "POST"@.len() == 4);
        assert("/auth/service-authorization"@.len() == 27 && "/auth/service-authorization/start"@.len() == 33);
        assert(status && link && !page && !write); // checks owner_link_key_route_rule as access-owner_link_key_route_rule with check_owner_link_key_route in account_access::owner_link_routes_are_exact
    }
}

pub fn check_owner_link_selectors() {
    let plain = owner_link_selectors(64, None);
    let catalog = owner_link_selectors(64, Some("skill_catalog"));
    let short = owner_link_selectors(63, None);
    let other = owner_link_selectors(64, Some("other"));
    proof {
        reveal_strlit("skill_catalog");
        reveal_strlit("other");
        assert("skill_catalog"@.len() == 13 && "other"@.len() == 5);
        assert(plain && catalog && !short && !other); // checks owner_link_selectors_rule as access-owner_link_selectors_rule with check_owner_link_selectors in account_access::owner_link_needs_a_full_digest_and_a_known_purpose
    }
}

pub fn check_owner_link_status() {
    let unread = owner_link_status(true, false);
    let missing = owner_link_status(false, true);
    let complete = owner_link_status(false, false);
    assert(unread@ == "unknown"@ && missing@ == "authorization_required"@ && complete@ == "authorized"@); // checks owner_link_status_rule as access-owner_link_status_rule with check_owner_link_status in account_access::owner_link_status_is_authorized_only_on_complete_evidence
}

pub fn check_owner_review(confirmed: Option<bool>, missing: bool) {
    let stale = owner_review(false, confirmed, missing);
    let shown = owner_review(true, None, missing);
    let begun = owner_review(true, Some(true), true);
    let changed = owner_review(true, Some(false), true);
    let complete = owner_review(true, Some(true), false);
    assert(stale is Changed && shown is Show && begun is Begin && changed is Changed && complete is Changed); // checks owner_review_rule as access-owner_review_rule with check_owner_review in account_access::consent_begins_only_on_the_reviewed_services
}

pub fn check_signed_person_reads_quota(proxy: bool, person: bool, bound: bool) {
    let limits = signed_person_reads_quota(true, true, false, "GET", "/api/v1/account/quota");
    let direct = signed_person_reads_quota(false, person, bound, "GET", "/api/v1/account/quota");
    let other = signed_person_reads_quota(proxy, false, bound, "GET", "/api/v1/account/quota");
    let acting = signed_person_reads_quota(proxy, person, true, "GET", "/api/v1/account/quota");
    let write = signed_person_reads_quota(proxy, person, bound, "POST", "/api/v1/account/quota");
    let deletion = signed_person_reads_quota(proxy, person, bound, "GET", "/api/v1/account/deletion");
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
        reveal_strlit("/api/v1/account/quota");
        reveal_strlit("/api/v1/account/deletion");
        assert(limits && !direct && !other && !acting && !write && !deletion); // checks signed_person_quota_rule as access-signed_person_quota_rule with check_signed_person_reads_quota in account_access::signed_person_reads_only_the_account_limits
    }
}

} // verus!
