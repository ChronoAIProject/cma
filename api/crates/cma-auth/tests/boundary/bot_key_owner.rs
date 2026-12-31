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
