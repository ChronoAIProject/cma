use super::*;
use serde_json::json;

fn catalog() -> RequestableCatalog {
    RequestableCatalog::new(vec![
        RequestableService {
            catalog_id: "catalog-b".into(),
            slug: "formalization-service".into(),
            name: "Public Formalization".into(),
            approval_fingerprint: "a".repeat(64),
        },
        RequestableService {
            catalog_id: "catalog-a".into(),
            slug: "formalization".into(),
            name: "A Formalization Service".into(),
            approval_fingerprint: "a".repeat(64),
        },
    ])
    .unwrap()
}

#[test]
fn catalog_lookup_distinguishes_exact_miss_empty_search_and_current_reach() {
    let catalog = catalog();
    let granted = vec![crate::ServiceId::new("formalization")];
    let result = |arguments| {
        let selector = serde_json::from_value::<CatalogLookup>(arguments).unwrap();
        serde_json::to_value(catalog.lookup(&selector, &granted).unwrap()).unwrap()
    };
    assert_eq!(
        result(json!({"catalog_id": "catalog-a"})),
        json!({"status":"found","items":[{
            "catalog_id":"catalog-a", "slug":"formalization", "name":"A Formalization Service",
            "requestable":true, "granted":true
        }],"more":false})
    );
    assert_eq!(
        result(json!({"slug": "missing"})),
        json!({"status":"unlisted"})
    );
    assert_eq!(
        result(json!({"query": "missing"})),
        json!({"status":"found","items":[],"more":false})
    );
    let one = result(json!({"query": "formalization", "limit": 1}));
    assert_eq!(one["items"][0]["slug"], "formalization");
    assert_eq!(one["more"], true);
}

#[test]
fn selectors_validate_before_any_read() {
    for arguments in [
        json!({"query":"formalization","slug":"formalization"}),
        json!({"slug":"formalization","limit":2}),
        json!({"catalog_id":"catalog-a","owner":"untrusted"}),
    ] {
        assert!(serde_json::from_value::<CatalogLookup>(arguments).is_err());
    }
    for arguments in [
        json!({"query":""}),
        json!({"query":"line\nbreak"}),
        json!({"query":"界".repeat(43)}),
        json!({"query":"formalization","limit":21}),
        json!({"slug":"../other"}),
    ] {
        let selector = serde_json::from_value::<CatalogLookup>(arguments).unwrap();
        assert_eq!(selector.validate(), Err(AgentAccessError::Invalid));
    }
}

#[test]
fn complete_catalog_refuses_duplicate_identity_and_unsafe_labels() {
    let catalog = catalog();
    let mut entries = catalog.entries().to_vec();
    entries[1].catalog_id = entries[0].catalog_id.clone();
    assert!(RequestableCatalog::new(entries).is_err());
    let mut entries = catalog.entries().to_vec();
    entries[1].slug = entries[0].slug.clone();
    assert!(RequestableCatalog::new(entries).is_err());
    let mut entries = catalog.entries().to_vec();
    entries[1].name = "Hidden direction \u{202e}".into();
    assert!(RequestableCatalog::new(entries).is_err());
}

#[test]
fn binding_current_listing_does_not_reauthorize_retained_reach() {
    let catalog = catalog();
    let retained = ServiceId::new("retained");
    let selected = ServiceId::new("formalization");
    let bindings = catalog
        .bind_missing(&[retained.clone(), selected.clone()], &[retained])
        .unwrap();
    assert_eq!(
        bindings,
        [CatalogBinding {
            slug: selected.clone(),
            catalog_id: "catalog-a".into(),
            approval_fingerprint: "a".repeat(64),
        }]
    );
    assert_eq!(catalog.verify_bindings(&bindings), Ok(()));
    assert_eq!(
        RequestableCatalog::new(vec![])
            .unwrap()
            .verify_bindings(&bindings),
        Err(AgentAccessError::CatalogUnlisted),
    );
    let mut entries = catalog.entries().to_vec();
    entries
        .iter_mut()
        .find(|entry| entry.slug == selected.as_str())
        .unwrap()
        .catalog_id = "new-listing".into();
    assert_eq!(
        RequestableCatalog::new(entries)
            .unwrap()
            .verify_bindings(&bindings),
        Err(AgentAccessError::CatalogChanged),
    );
}
