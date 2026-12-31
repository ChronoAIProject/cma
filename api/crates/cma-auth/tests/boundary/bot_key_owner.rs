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
