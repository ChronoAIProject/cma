use cma_core_store::retired_credentials::identity::*;
use cma_core_store::retired_credentials::key::{stored_credential_query, RetiredKey};
use cma_core_store::retired_credentials::rules::*;
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};

fn sandbox() -> SandboxId {
    SandboxId("sbx_one".into())
}

fn owner() -> SubjectId {
    SubjectId("person".into())
}

fn known(key: &str) -> bool {
    key.starts_with("key")
}

fn revocation() -> Document {
    doc! {
        "_id": "sbx_one:key-1", "document_schema_version": 1_i64, "sandbox_id": "sbx_one",
        "owner": "person", "provider_key_id": "key-1",
    }
}

fn material() -> Document {
    doc! {
        "_id": "sbx_one:00000000000000000007", "document_schema_version": 1_i64,
        "sandbox_id": "sbx_one", "owner": "person", "generation": 7_i64,
        "provider_key_id": "key-1",
    }
}

fn generation(row: Document) -> Option<u64> {
    mongodb::bson::deserialize_from_document::<RetirementMaterial>(row)
        .ok()?
        .qualify(&sandbox(), &owner(), known)
        .ok()
}

#[test]
fn mint_is_a_prefixed_uuid_or_a_digest() {
    assert!(credential_issuance_mint_matches(Some(true), false));
    assert!(!credential_issuance_mint_matches(Some(false), false));
    assert!(valid_issuance_mint_id(
        "mint_5f0c6c1e-6d4c-4a5e-9f6b-2d9d3c1b7a11"
    ));
    assert!(valid_issuance_mint_id(&"a0".repeat(32)));
    for refused in [
        "",
        "mint_",
        "mint_zz",
        "5f0c6c1e-6d4c-4a5e-9f6b-2d9d3c1b7a11",
    ] {
        assert!(!valid_issuance_mint_id(refused), "{refused}");
    }
    assert!(!valid_issuance_digest(&"A0".repeat(32)));
    assert!(!valid_issuance_digest(&"a0".repeat(31)));
}

#[test]
fn row_id_joins_sandbox_and_suffix() {
    assert_eq!(retired_credential_id("sbx", "key"), "sbx:key");
    assert_eq!(credential_id(&sandbox(), 7), "sbx_one:00000000000000000007");
    assert_eq!(
        credential_id(&sandbox(), u64::MAX),
        "sbx_one:18446744073709551615"
    );
    assert_eq!(revocation_id(&sandbox(), "key-1"), "sbx_one:key-1");
}

#[test]
fn row_belongs_to_the_exact_sandbox_and_owner() {
    let release = |row| qualify_retirement_revocation(row, &sandbox(), &owner(), known).ok();
    assert_eq!(release(revocation()).as_deref(), Some("key-1"));
    for (field, value) in [
        ("_id", "sbx_one:key-2"),
        ("sandbox_id", "sbx_two"),
        ("owner", "other"),
        ("provider_key_id", "foreign"),
    ] {
        let mut row = revocation();
        row.insert(field, value);
        assert_eq!(release(row), None, "{field}");
    }
    let mut old = revocation();
    old.insert("document_schema_version", 2_i64);
    assert_eq!(release(old), None);
    let mut extra = revocation();
    extra.insert("note", "unknown field");
    assert_eq!(release(extra), None);
}

#[test]
fn sealed_generation_is_found_under_another_key() {
    let (sandbox, owner) = (sandbox(), owner());
    let mut retired = RetiredKey {
        sandbox: &sandbox,
        owner: &owner,
        key: "key-1",
        generation: Some(7),
        sealed_generation: None,
        connection_ref: None,
    };
    let key = doc! {"sandbox_id": "sbx_one", "provider_key_id": "key-1"};
    assert_eq!(stored_credential_query(&retired), key);
    retired.sealed_generation = Some(7);
    assert_eq!(
        stored_credential_query(&retired),
        doc! {"$or": [key, {"_id": "sbx_one:00000000000000000007"}]}
    );
    // The requested key has no row, and another key holds the sealed generation.
    let mut foreign = material();
    foreign.insert("provider_key_id", "key-2");
    let stored = generation(foreign).unwrap();
    assert!(!retired_credential_material_matches(
        false,
        "key-2",
        retired.key,
        stored,
        retired.generation,
        true
    ));
}

#[test]
fn stored_generation_is_positive() {
    assert_eq!(generation(material()), Some(7));
    for stored in [0_i64, -1, i64::MIN, 8] {
        let mut row = material();
        row.insert("generation", stored);
        assert_eq!(generation(row), None, "{stored}");
    }
    assert_eq!(
        retired_credential_generation(i64::MAX),
        Some(i64::MAX as u64)
    );
}

#[test]
fn only_a_managed_source_with_a_valid_route_is_retired() {
    assert!(retired_credential_source_allowed(true, None));
    assert!(retired_credential_source_allowed(true, Some(true)));
    assert!(!retired_credential_source_allowed(true, Some(false)));
    assert!(!retired_credential_source_allowed(false, None));

    assert_eq!(generation(material()), Some(7));
    let mut routed = material();
    routed.insert("github_route", doc! {"service_id": "github", "catalog_id": "catalog"});
    assert_eq!(generation(routed), Some(7));

    let mut foreign = material();
    foreign.insert("owner", "other");
    let mut bad_route = material();
    bad_route.insert("github_route", doc! {"service_id": "", "catalog_id": "catalog"});
    let mut supplied = material();
    supplied.insert("source", doc! {"kind": "provided", "key_sha256": "1".repeat(64)});
    for row in [foreign, bad_route, supplied] {
        let row: RetirementMaterial = mongodb::bson::deserialize_from_document(row).unwrap();
        assert!(matches!(
            row.qualify(&sandbox(), &owner(), known),
            Err(cma_core_store::retired_credentials::RetiredCredentialError::Custody)
        ));
    }
}

#[test]
fn sealed_connection_matches_the_stored_service() {
    assert!(retired_credential_connection_matches(None, None));
    assert!(retired_credential_connection_matches(
        None,
        Some("retained")
    ));
    assert!(retired_credential_connection_matches(
        Some("retained"),
        Some("retained")
    ));
    assert!(!retired_credential_connection_matches(
        Some("retained"),
        None
    ));
    assert!(!retired_credential_connection_matches(
        Some("retained"),
        Some("other")
    ));
}

#[test]
fn one_credential_with_the_exact_key_and_generation_is_removed() {
    let accepts = retired_credential_material_matches;
    assert!(accepts(false, "key", "key", 2, Some(2), true));
    assert!(!accepts(true, "key", "key", 2, Some(2), true));
    assert!(!accepts(false, "other", "key", 2, Some(2), true));
    assert!(!accepts(false, "key", "key", 2, None, true));
    assert!(!accepts(false, "key", "key", 2, Some(1), true));
    assert!(!accepts(false, "key", "key", 2, Some(3), true));
    assert!(!accepts(false, "key", "key", 2, Some(2), false));
}

#[test]
fn one_revocation_with_a_known_generation_is_removed() {
    let accepts = retired_credential_revocation_matches;
    assert!(accepts(false, true, "key", "key", Some(2)));
    assert!(!accepts(true, true, "key", "key", Some(2)));
    assert!(!accepts(false, false, "key", "key", Some(2)));
    assert!(!accepts(false, true, "other", "key", Some(2)));
    assert!(!accepts(false, true, "key", "key", None));
}

#[test]
fn removal_needs_one_acknowledgement() {
    assert!(retired_credential_delete_applied(1));
    assert!(!retired_credential_delete_applied(0));
    assert!(!retired_credential_delete_applied(2));
}
