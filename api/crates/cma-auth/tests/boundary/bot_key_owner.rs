use cma_auth::bot_key_rules::provider_bot_owner_matches;
use cma_types::{resource_access::ResourceOwner, SubjectId};

#[test]
fn provider_bot_key_preserves_personal_and_organization_provenance() {
    let personal = ResourceOwner::Person {
        subject: SubjectId::new("owner"),
    };
    let org = ResourceOwner::Organization {
        subject: SubjectId::new("owner"),
    };

    assert!(provider_bot_owner_matches(
        &personal,
        Some("personal"),
        None,
        Some(false)
    ));
    assert!(!provider_bot_owner_matches(
        &personal,
        Some("org"),
        Some("owner"),
        Some(true)
    ));
    assert!(!provider_bot_owner_matches(&personal, None, None, None));
    assert!(provider_bot_owner_matches(
        &org,
        Some("org"),
        Some("owner"),
        Some(true)
    ));
    assert!(provider_bot_owner_matches(
        &org,
        Some("org"),
        Some("owner"),
        None
    ));
    assert!(!provider_bot_owner_matches(
        &org,
        Some("org"),
        Some("owner"),
        Some(false)
    ));
    assert!(!provider_bot_owner_matches(
        &org,
        Some("org"),
        Some("other"),
        Some(true)
    ));
    assert!(!provider_bot_owner_matches(
        &org,
        Some("org"),
        None,
        Some(true)
    ));
    assert!(!provider_bot_owner_matches(
        &org,
        Some("personal"),
        Some("owner"),
        Some(true)
    ));
}

#[test]
fn bot_service_requires_an_exact_complete_listing() {
    use cma_auth::bot_key_rules::{
        bot_service_listing, bot_service_matches, bot_service_selection, BotServiceView,
    };

    assert!(bot_service_listing(1, 1000, Some(1000)));
    assert!(!bot_service_listing(0, 1, Some(1)));
    assert!(!bot_service_listing(1, 1001, None));
    assert!(!bot_service_listing(1, 4, Some(5)));
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("owner"),
    };
    let service = BotServiceView {
        id: "api",
        slug: Some("service"),
        active: true,
        kind: Some("personal"),
        organization: None,
        allowed: None,
    };
    assert!(bot_service_matches(&owner, "api", &service));
    assert!(bot_service_matches(&owner, "service", &service));
    assert!(!bot_service_matches(&owner, "other", &service));
    assert_eq!(
        bot_service_selection(&owner, "service", std::slice::from_ref(&service)),
        Some("api")
    );
    let inactive = BotServiceView {
        active: false,
        ..service
    };
    assert_eq!(
        bot_service_selection(&owner, "service", std::slice::from_ref(&inactive)),
        None
    );
    assert_eq!(
        bot_service_selection(&owner, "service", &[service, inactive]),
        None
    );
}

#[test]
fn normalized_provider_ids_require_nonzero_hex_and_unique_text() {
    use cma_auth::bot_key_rules::{provider_grant_id_unseen, provider_grant_identifier};

    assert!(!provider_grant_identifier(b""));
    assert!(!provider_grant_identifier(b"0000-0000"));
    assert!(!provider_grant_identifier(b"zz-gg-xx"));
    assert!(provider_grant_identifier(b"0000-1000"));
    assert!(provider_grant_identifier(b"0000-F000"));
    assert!(provider_grant_id_unseen("abc", &[]));
    assert!(provider_grant_id_unseen("abc", &["ABC"]));
    assert!(!provider_grant_id_unseen("abc", &["ABC", "abc"]));
}

#[test]
fn provider_key_requires_exact_revision_scope_and_ids() {
    use cma_auth::bot_key_rules::{
        issued_grant_ids_match, issued_grant_is_bounded, issued_key_metadata,
    };

    assert!(issued_key_metadata("key-1", " secret ", "proxy read", 1));
    assert!(!issued_key_metadata("key-1", "\u{2003}", "proxy read", 1));
    assert!(!issued_key_metadata("key-1", "secret", "proxy read", 0));
    assert!(!issued_key_metadata("key-1", "secret", "read proxy", 1));
    assert!(!issued_key_metadata("key/1", "secret", "proxy read", 1));

    assert!(issued_grant_ids_match(Some(&["a", "b"]), Some(&["a", "b"])));
    assert!(!issued_grant_ids_match(
        Some(&["a", "b"]),
        Some(&["b", "a"])
    ));
    assert!(!issued_grant_ids_match(Some(&["a"]), Some(&[])));
    assert!(!issued_grant_ids_match(None, Some(&[])));
    assert!(issued_grant_ids_match(Some(&[]), Some(&[])));

    assert!(issued_grant_is_bounded(false, false, false));
    assert!(!issued_grant_is_bounded(true, false, false));
    assert!(!issued_grant_is_bounded(false, true, false));
    assert!(!issued_grant_is_bounded(false, false, true));
}

#[test]
fn fingerprint_has_original_grant_order() {
    use cma_auth::bot_key_rules::provider_grant_digest_fields;

    let service = ["service-a", "service-b"];
    let node = ["node-c"];
    let fields = provider_grant_digest_fields("proxy read", &service, &node, true, false);
    assert_eq!(fields.scopes, "proxy read");
    assert_eq!(fields.id_lists[0], ["service-a", "service-b"]);
    assert_eq!(fields.id_lists[1], ["node-c"]);
    assert_eq!(fields.flags, [1, 0]);
    let fields = provider_grant_digest_fields("proxy read", &service, &[], false, true);
    assert!(fields.id_lists[1].is_empty());
    assert_eq!(fields.flags, [0, 1]);
}

#[test]
fn approval_scope_uses_the_first_matching_connection_and_exact_nodes() {
    use cma_auth::bot_key_rules::{
        approval_key_covers, approval_service_grant, ApprovalKeyLimits, ApprovalService,
    };

    let route_nodes = ["node-1".to_owned()];
    let services = [
        ApprovalService {
            id: "other",
            owner_id: "owner",
            owner_kind: "organization",
            automatic: false,
            route_nodes: None,
        },
        ApprovalService {
            id: "service",
            owner_id: "owner",
            owner_kind: "personal",
            automatic: true,
            route_nodes: Some(&route_nodes),
        },
        ApprovalService {
            id: "service",
            owner_id: "owner",
            owner_kind: "organization",
            automatic: false,
            route_nodes: None,
        },
    ];
    let grant = approval_service_grant("service", "owner", "organization", &services).unwrap();
    assert!(!grant.owned);
    assert!(grant.automatic);
    assert_eq!(grant.nodes, ["node-1"]);
    assert!(approval_service_grant("missing", "owner", "organization", &services).is_none());

    let service_ids = ["service".to_owned()];
    let mut limits = ApprovalKeyLimits {
        service_ids: &service_ids,
        node_ids: &[],
        all_services: false,
        all_nodes: false,
        auto_connected: false,
    };
    assert!(!approval_key_covers(&limits, "service", &grant));
    limits.node_ids = &route_nodes;
    assert!(approval_key_covers(&limits, "service", &grant));
    limits.service_ids = &[];
    limits.all_services = true;
    assert!(!approval_key_covers(&limits, "service", &grant));
    let grant = approval_service_grant("other", "owner", "organization", &services).unwrap();
    assert!(approval_key_covers(&limits, "other", &grant));
}

#[test]
fn scope_plan_ids_are_bounded_valid_and_unique() {
    use cma_auth::bot_key_rules::{exact_scope_id_count, exact_scope_id_list_allowed};

    let values: Vec<_> = (0..1000).map(|index| format!("node-{index}")).collect();
    assert!(exact_scope_id_list_allowed(&values));
    let mut too_many = values;
    too_many.push("node-1000".into());
    assert!(!exact_scope_id_list_allowed(&too_many));
    assert!(!exact_scope_id_list_allowed(&["node/path".into()]));
    assert!(exact_scope_id_count(2, 2));
    assert!(!exact_scope_id_count(2, 1));
}

#[test]
fn provided_keys_keep_both_namespaces_and_suffix_edges() {
    use cma_auth::bot_key_rules::provided_key_allowed;

    for prefix in ["nyxid_ag_", "nyx_"] {
        for (length, valid) in [(15, false), (16, true), (128, true), (129, false)] {
            let value = format!("{prefix}{}", "a".repeat(length));
            assert_eq!(provided_key_allowed(value.as_bytes()), valid);
        }
        assert!(provided_key_allowed(
            format!("{prefix}Ab09_-0123456789").as_bytes()
        ));
        assert!(!provided_key_allowed(
            format!("{prefix}Ab09_.0123456789").as_bytes()
        ));
    }
    assert!(!provided_key_allowed(b"other_1234567890123456"));
}

#[test]
fn retirement_binds_operation_owner_request_and_terminal_state() {
    use cma_auth::bot_key_rules::{retirement_receipt_matches, RetirementReceiptView};

    let mut receipt = RetirementReceiptView {
        operation: "mint",
        owner: "person",
        digest: "fixture",
        id: "receipt",
        revision: 1,
        revoked: false,
        key: None,
    };
    let accepted = |row: &RetirementReceiptView<'_>| {
        retirement_receipt_matches(row, "mint", "person", "fixture")
    };
    assert!(accepted(&receipt));
    assert!(!retirement_receipt_matches(
        &receipt, "other", "person", "fixture"
    ));
    assert!(!retirement_receipt_matches(
        &receipt, "mint", "wrong", "fixture"
    ));
    assert!(!retirement_receipt_matches(
        &receipt,
        "mint",
        "person",
        "different"
    ));
    receipt.revision = 0;
    assert!(!accepted(&receipt));
    receipt.revision = 1;
    receipt.key = Some("key-1");
    assert!(!accepted(&receipt));
    receipt.revoked = true;
    assert!(accepted(&receipt));
    receipt.key = Some("key/1");
    assert!(!accepted(&receipt));
    receipt.key = None;
    assert!(!accepted(&receipt));
}

#[test]
fn approval_readback_requires_a_current_exact_personal_key() {
    use cma_auth::bot_key_rules::{approving_key_expiry, approving_key_identity, ApprovingKeyView};

    let mut key = ApprovingKeyView {
        id: "key-1",
        source: Some((1, Some("personal"))),
        purpose: "general",
        active: true,
        revision: 1,
        scopes: &["read", "proxy"],
    };
    assert!(approving_key_identity(&key, "key-1"));
    assert!(!approving_key_identity(&key, "key-2"));
    key.source = Some((2, Some("personal")));
    assert!(!approving_key_identity(&key, "key-1"));
    key.source = Some((1, Some("organization")));
    assert!(!approving_key_identity(&key, "key-1"));
    key.source = Some((1, Some("personal")));
    key.scopes = &["proxy:write"];
    assert!(!approving_key_identity(&key, "key-1"));

    assert!(approving_key_expiry(None));
    assert!(!approving_key_expiry(Some(None)));
    assert!(!approving_key_expiry(Some(Some(0))));
    assert!(approving_key_expiry(Some(Some(1))));
}
