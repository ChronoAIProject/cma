//! Validate owned edges without trusting a single denormalized identity.
use super::*;
use crate::store::account_erasure::profile_graph_rules::{
    first_owned_profile, profile_reference, profile_revision, ProfileRevisionObservation,
};
use std::collections::BTreeMap;
/// Any available identity can establish that a damaged row belongs to this
/// cohort. Never silently lose an owned edge because one query field is bad.
// formal: core — Resolve the actual nested, outer and key owners in the checked order, then pass every stored field to the Profile revision rule. | BSON and BTreeMap | A damaged revision refuses with its first observed owner's subject. | store::account_erasure::profile_graph_rules::profile_revision
pub(super) fn owned_revision<'a>(
    name: &'static str,
    row: &Document,
    owners: &'a BTreeMap<String, (String, u8)>,
) -> Result<Option<(&'a str, &'a str, u64)>, Error> {
    let record = row.get_document("record").ok();
    let nested_id = record.and_then(|record| record.get_str("profile_id").ok());
    let stored_id = row.get_str("profile_id").ok();
    let key = row.get_str("_id").ok();
    let key_id = key.and_then(|key| key.rsplit_once(':').map(|(id, _)| id));
    let candidate = first_owned_profile(
        nested_id.and_then(|id| owners.get_key_value(id)),
        stored_id.and_then(|id| owners.get_key_value(id)),
        key_id.and_then(|id| owners.get_key_value(id)),
    );
    let Some((id, (owner, kind))) = candidate else {
        return Ok(None);
    };
    let observation = ProfileRevisionObservation {
        collection: name,
        kind: *kind,
        stored_id,
        nested_id,
        stored_revision: number(row.get("revision")),
        nested_revision: record.and_then(|record| number(record.get("revision"))),
        key,
        schema_valid: crate::store::sandbox_mongo::require_version(row).is_ok(),
        content_document: record.is_some_and(|record| record.get_document("content").is_ok()),
    };
    profile_revision(id, observation)
        .map(|revision| Some((id.as_str(), owner.as_str(), revision)))
        .ok_or_else(|| Error::InvalidRecord(name).attribute(owner))
}
pub(in crate::store::account_erasure::profile_refs) fn key(id: &str, revision: u64) -> String {
    format!("{id}:{revision:010}")
}
fn number(value: Option<&Bson>) -> Option<u64> {
    match value {
        Some(Bson::Int32(v)) => u64::try_from(*v).ok(),
        Some(Bson::Int64(v)) => u64::try_from(*v).ok(),
        _ => None,
    }
}
// formal: core — Walk BSON documents and arrays and keep each reference selected by the checked rule. | BSON and BTreeSet | Pass both decoded identity columns and the revision from the same document. | store::account_erasure::profile_graph_rules::profile_reference
pub(super) fn collect(value: Option<&Bson>, output: &mut BTreeSet<String>) {
    match value {
        Some(Bson::Document(row)) => {
            if let Some((id, revision)) = profile_reference(
                row.get_str("id").ok(),
                row.get_str("profile_id").ok(),
                number(row.get("revision")),
            ) {
                output.insert(key(id, revision));
            }
            for value in row.values() {
                collect(Some(value), output);
            }
        }
        Some(Bson::Array(values)) => {
            for value in values {
                collect(Some(value), output);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
#[test]
fn retained_profile_reference_uses_the_first_decoded_id() {
    let nested = Bson::Document(doc! {
        "first": {"id":"sbp_first","profile_id":"sbp_unused","revision":1_i32},
        "items": [
            {"id":"foreign","profile_id":"agp_hidden","revision":2_i64},
            {"id":false,"profile_id":"agp_fallback","revision":3_i64},
            {"id":"sbq_wrong_prefix","revision":4_i64},
            {"id":"wkp_no_revision"},
            {"id":"wkp_last","revision":5_i64},
        ],
    });
    let mut observed = BTreeSet::new();
    collect(Some(&nested), &mut observed);
    assert_eq!(
        observed,
        BTreeSet::from([
            "agp_fallback:0000000003".to_owned(),
            "sbp_first:0000000001".to_owned(),
            "wkp_last:0000000005".to_owned(),
        ]),
    );
}

#[cfg(test)]
#[test]
fn retained_profile_revision_requires_exact_owned_key() {
    let owners = BTreeMap::from([
        ("sbp_owner".into(), ("owner".into(), 0)),
        ("sbp_other".into(), ("other".into(), 0)),
    ]);
    let schema = crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
    let collection = "sandbox_profile_revisions";
    let valid = doc! {
        "_id": "sbp_owner:0000000001",
        "document_schema_version": schema,
        "profile_id": "sbp_owner",
        "revision": 1_i64,
        "record": {"profile_id": "sbp_owner", "revision": 1_i32, "content": {}},
    };
    assert_eq!(
        owned_revision(collection, &valid, &owners).unwrap(),
        Some(("sbp_owner", "owner", 1))
    );
    assert!(owned_revision("workspace_profile_revisions", &valid, &owners).is_err());
    assert!(owned_revision(collection, &valid, &BTreeMap::new())
        .unwrap()
        .is_none());

    let check_corruption = |row: &Document, subject| {
        let expected = Error::InvalidRecord(collection).attribute(subject);
        let actual = owned_revision(collection, row, &owners).unwrap_err();
        assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
    };
    let mut row = valid.clone();
    row.insert("profile_id", "sbp_other");
    check_corruption(&row, "owner");
    row.get_document_mut("record").unwrap().remove("profile_id");
    check_corruption(&row, "other");
    row.remove("profile_id");
    check_corruption(&row, "owner");

    for (field, value) in [
        ("_id", Bson::String("sbp_owner:1".into())),
        ("_id", Bson::String("sbp_owner:0000000002".into())),
        ("document_schema_version", Bson::Int64(schema + 1)),
        ("revision", Bson::Int64(2)),
    ] {
        let mut row = valid.clone();
        row.insert(field, value);
        check_corruption(&row, "owner");
    }
    let mut row = valid;
    row.get_document_mut("record").unwrap().remove("content");
    check_corruption(&row, "owner");
}
