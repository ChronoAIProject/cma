use cma_auth::account_access_rules::*;
use cma_types::SubjectId;

#[test]
fn key_identity_preserves_id_and_expiry() {
    assert_eq!(
        account_key_identity(Some(Some(7)), false, Some("key"), true),
        Some(("key", Some(7)))
    );
    assert_eq!(
        account_key_identity(Some(None::<u64>), false, Some("key"), true),
        Some(("key", None))
    );
    assert_eq!(
        account_key_identity(Some(Some(7)), true, Some("key"), true),
        None
    );
    assert_eq!(
        account_key_identity(Some(Some(7)), false, Some("key"), false),
        None
    );
    assert_eq!(
        account_key_identity(None::<Option<u64>>, false, Some("key"), true),
        None
    );
    assert_eq!(account_key_identity(Some(Some(7)), false, None, true), None);
}

#[test]
fn account_read_requires_direct_get_and_export_capability() {
    use AccountReadRoute::{Audit, Refuse, Session};
    assert_eq!(
        account_read_route("GET", "/auth/session", false, true, false),
        Session
    );
    for path in [
        "/api/v1/account/quota",
        "/api/v1/account/legal-consent",
        "/api/v1/account/deletion",
    ] {
        assert_eq!(account_read_route("GET", path, false, true, false), Audit);
        assert_eq!(account_read_route("POST", path, false, true, true), Refuse);
        assert_eq!(account_read_route("HEAD", path, false, true, true), Refuse);
        assert_eq!(account_read_route("GET", path, true, true, true), Refuse);
        assert_eq!(account_read_route("GET", path, false, false, true), Refuse);
    }
    for path in [
        "/api/v1/account/privacy-export",
        "/api/v1/account/privacy-export/agents/{id}/transcript",
    ] {
        assert_eq!(account_read_route("GET", path, false, true, true), Audit);
        assert_eq!(account_read_route("GET", path, false, true, false), Refuse);
    }
    assert_eq!(
        account_read_route("GET", "/api/v1/account/quota/", false, true, true),
        Refuse
    );
}

#[test]
fn deletion_key_permits_status_without_write_authority() {
    let path = "/api/v1/account/deletion";
    assert!(deletion_read_access(false, true, "GET", path));
    assert!(!deletion_read_access(false, true, "POST", path));
    assert!(!deletion_read_access(
        false,
        true,
        "GET",
        "/api/v1/account/quota"
    ));
    assert!(!deletion_read_access(false, false, "GET", path));
    assert!(deletion_read_access(true, false, "POST", path));
}

#[test]
fn bot_login_is_attached_only_for_inline_creation() {
    use BotKeyRoute::{AttachLogin, ReadLocally, Refuse, VerifyLogin};
    assert_eq!(bot_key_route("GET", "/api/v1/bots", true), ReadLocally);
    assert_eq!(
        bot_key_route("HEAD", "/api/v1/bots/{bot_id}", true),
        ReadLocally
    );
    assert_eq!(bot_key_route("POST", "/api/v1/bots", true), AttachLogin);
    assert_eq!(
        bot_key_route("POST", "/api/v1/bots/{bot_id}", true),
        VerifyLogin
    );
    assert_eq!(bot_key_route("POST", "", true), VerifyLogin);
    assert_eq!(bot_key_route("POST", "/api/v1/bots", false), Refuse);
}

#[test]
fn lookup_subject_must_match_exactly() {
    let owner = SubjectId::new("owner");
    assert!(matches_lookup_subject(&owner, &SubjectId::new("owner")));
    assert!(!matches_lookup_subject(&owner, &SubjectId::new("Owner")));
}

#[test]
fn creation_readback_requires_exact_owner_key_and_scope() {
    let owner = SubjectId::new("owner");
    let other = SubjectId::new("other");
    assert!(creation_key_readback(
        &owner,
        &owner,
        "key",
        Some("key"),
        true
    ));
    assert!(!creation_key_readback(
        &owner,
        &other,
        "key",
        Some("key"),
        true
    ));
    assert!(!creation_key_readback(
        &owner,
        &owner,
        "key",
        Some("KEY"),
        true
    ));
    assert!(!creation_key_readback(&owner, &owner, "key", None, true));
    assert!(!creation_key_readback(
        &owner,
        &owner,
        "key",
        Some("key"),
        false
    ));
}

#[test]
fn privacy_export_needs_the_same_live_caller() {
    let caller = SubjectId::new("owner");
    let other = SubjectId::new("other");
    assert!(privacy_export_visible(
        &caller,
        None,
        Some(&caller),
        false,
        true,
        true
    ));
    assert!(privacy_export_visible(
        &caller,
        Some(&caller),
        None,
        false,
        true,
        true
    ));
    assert!(!privacy_export_visible(
        &caller,
        Some(&other),
        Some(&other),
        false,
        true,
        true
    ));
    assert!(!privacy_export_visible(
        &caller,
        Some(&caller),
        None,
        true,
        true,
        true
    ));
    assert!(!privacy_export_visible(
        &caller,
        Some(&caller),
        None,
        false,
        false,
        true
    ));
    assert!(!privacy_export_visible(
        &caller,
        Some(&caller),
        None,
        false,
        true,
        false
    ));
}

#[test]
fn subscription_audit_uses_the_scoped_caller() {
    assert_eq!(
        subscription_audit(false, true, Some("key")),
        Some(("agent_key", Some("key")))
    );
    assert_eq!(
        subscription_audit(true, true, Some("key")),
        Some(("signed_person", None))
    );
    assert_eq!(subscription_audit(true, false, None), Some(("owner", None)));
    assert_eq!(subscription_audit(false, true, None), None);
}

#[test]
fn optional_credential_expiry_is_strict() {
    assert!(optional_expiry_live(None));
    assert!(optional_expiry_live(Some(Some(1))));
    assert!(!optional_expiry_live(Some(Some(0))));
    assert!(!optional_expiry_live(Some(None)));
}

#[test]
fn creation_ceiling_cannot_restore_expired_authority() {
    assert!(creation_ceiling_allows(true, None));
    assert!(creation_ceiling_allows(true, Some(true)));
    assert!(!creation_ceiling_allows(true, Some(false)));
    assert!(!creation_ceiling_allows(false, Some(true)));
}

#[test]
fn only_the_statement_of_a_person_answers_without_a_stored_sign_in() {
    use LookupAuthority::{Refuse, Statement, StoredOwner};
    for person in [false, true] {
        assert_eq!(lookup_authority(person, Some(true)), StoredOwner);
        assert_eq!(lookup_authority(person, Some(false)), Refuse);
    }
    assert_eq!(lookup_authority(true, None), Statement);
    assert_eq!(lookup_authority(false, None), Refuse);
}

#[test]
fn success_and_conflict_recheck_standing_and_the_key() {
    use CreationRecheck::{None, Standing, StandingAndKey};
    for status in [200, 204, 299, 409] {
        assert_eq!(creation_recheck(status, false), Standing);
        assert_eq!(creation_recheck(status, true), StandingAndKey);
    }
    for status in [199, 300, 401, 410, 500] {
        assert_eq!(creation_recheck(status, true), None);
    }
}

#[test]
fn approval_scope_refusals_preserve_exact_status_and_priority() {
    use ApprovalScopeRefusal::{ConnectionRequired, Forbidden, OwnerRequired, Unavailable};
    assert_eq!(
        approval_scope_refusal(true, false, None),
        ConnectionRequired
    );
    assert_eq!(
        approval_scope_refusal(false, false, Some(409)),
        ConnectionRequired
    );
    assert_eq!(
        approval_scope_refusal(false, false, Some(401)),
        OwnerRequired
    );
    assert_eq!(approval_scope_refusal(false, true, None), Unavailable);
    for status in [429, 500, 599] {
        assert_eq!(
            approval_scope_refusal(false, false, Some(status)),
            Unavailable
        );
    }
    for status in [400, 403, 408, 499, 600] {
        assert_eq!(
            approval_scope_refusal(false, false, Some(status)),
            Forbidden
        );
    }
}

#[test]
fn bot_scope_timeout_and_unavailability_are_retryable() {
    use BotScopeOutcome::{Allow, Forbidden, Unavailable};
    assert_eq!(bot_scope_outcome(Some(Ok(()))), Allow);
    assert_eq!(bot_scope_outcome(Some(Err(false))), Forbidden);
    assert_eq!(bot_scope_outcome(Some(Err(true))), Unavailable);
    assert_eq!(bot_scope_outcome(None), Unavailable);
}

#[test]
fn owner_link_routes_are_exact() {
    assert!(owner_link_key_route("GET", "/auth/service-authorization"));
    assert!(owner_link_key_route(
        "POST",
        cma_auth::auth::service_authorization::START_PATH
    ));
    for (method, path) in [
        ("HEAD", "/auth/service-authorization"),
        ("POST", "/auth/service-authorization"),
        ("GET", "/auth/service-authorization/start"),
        ("HEAD", "/auth/service-authorization/start"),
        ("GET", "/auth/service-authorization/callback"),
        ("POST", "/auth/service-authorization/start/"),
    ] {
        assert!(!owner_link_key_route(method, path), "{method} {path}");
    }
}

#[test]
fn owner_link_needs_a_full_digest_and_a_known_purpose() {
    assert!(owner_link_selectors(64, None));
    assert!(owner_link_selectors(64, Some("skill_catalog")));
    for bytes in [0, 63, 65] {
        assert!(!owner_link_selectors(bytes, None));
        assert!(!owner_link_selectors(bytes, Some("skill_catalog")));
    }
    for purpose in ["", "skill_catalog ", "Skill_catalog", "other"] {
        assert!(!owner_link_selectors(64, Some(purpose)));
    }
}

#[test]
fn owner_link_status_is_authorized_only_on_complete_evidence() {
    assert_eq!(owner_link_status(true, true), "unknown");
    assert_eq!(owner_link_status(true, false), "unknown");
    assert_eq!(owner_link_status(false, true), "authorization_required");
    assert_eq!(owner_link_status(false, false), "authorized");
}

#[test]
fn consent_begins_only_on_the_reviewed_services() {
    use OwnerReview::{Begin, Changed, Show};
    for confirmed in [None, Some(false), Some(true)] {
        for missing in [false, true] {
            assert_eq!(owner_review(false, confirmed, missing), Changed);
        }
    }
    assert_eq!(owner_review(true, None, false), Show);
    assert_eq!(owner_review(true, None, true), Show);
    assert_eq!(owner_review(true, Some(false), false), Changed);
    assert_eq!(owner_review(true, Some(false), true), Changed);
    assert_eq!(owner_review(true, Some(true), false), Changed);
    assert_eq!(owner_review(true, Some(true), true), Begin);
}

#[test]
fn signed_person_reads_only_the_account_limits() {
    let quota = "/api/v1/account/quota";
    assert!(signed_person_reads_quota(true, true, false, "GET", quota));
    assert!(!signed_person_reads_quota(false, true, false, "GET", quota));
    assert!(!signed_person_reads_quota(true, false, false, "GET", quota));
    assert!(!signed_person_reads_quota(true, true, true, "GET", quota));
    for method in ["HEAD", "POST", "PUT", "DELETE"] {
        assert!(!signed_person_reads_quota(true, true, false, method, quota));
    }
    for path in [
        "/auth/session",
        "/api/v1/account/deletion",
        "/api/v1/account/legal-consent",
        "/api/v1/account/privacy-export",
        "/api/v1/account/quota/",
    ] {
        assert!(!signed_person_reads_quota(true, true, false, "GET", path));
    }
}

#[test]
fn service_connection_identity_precedes_availability() {
    use service_connection::{
        select_service_connection as select, ConnectionCandidate, ConnectionSource::*,
    };
    let candidate = |source| ConnectionCandidate {
        exact_id: false,
        active: true,
        source,
    };
    let person = candidate(Personal);
    let org = candidate(Organization { allowed: true });
    let denied = candidate(Organization { allowed: false });
    let legacy = candidate(Unspecified);
    let inactive = ConnectionCandidate {
        active: false,
        ..person
    };
    let exact = ConnectionCandidate {
        exact_id: true,
        ..org
    };
    for key in [false, true] {
        assert_eq!(select(&[], key), None);
        assert_eq!(select(&[org, person], key), Some(1));
        assert_eq!(select(&[person, org], key), Some(0));
        assert_eq!(select(&[org, org], key), Some(0));
        assert_eq!(select(&[org, inactive], key), None);
        assert_eq!(select(&[inactive, org], key), None);
        assert_eq!(select(&[denied, person], key), Some(1));
        assert_eq!(select(&[person, exact], key), Some(1));
        assert_eq!(select(&[legacy, org], key), Some(1));
        assert_eq!(select(&[legacy], key), key.then_some(0));
        assert_eq!(select(&[denied, org], key), key.then_some(0));
    }
}

#[test]
fn owner_link_refusals_distinguish_hidden_targets_and_disabled_authorization() {
    use owner_refusal::{owner_refusal as choose, OwnerRefusal::*};
    for (code, enabled, expected) in [
        (400, true, Incomplete),
        (401, true, SignIn),
        (403, true, Account),
        (404, true, Account),
        (404, false, Disabled),
        (409, true, Changed),
        (415, true, Incomplete),
        (422, true, Incomplete),
        (503, true, Retry),
    ] {
        assert_eq!(choose(code, enabled, false), expected);
        assert_eq!(choose(code, enabled, true), KeepJson);
    }
}
