//! Compare query fields with the decoded profile aggregate.

use cma_kit_mongo::{record_bson, signed};
use mongodb::bson::{Bson, Document};

use crate::rules::{profile_query_fields_match, ProfileQueryValue};

use super::{document_encoding::ProfileDocumentInput, ProfileStoreError};

// formal: no decision — Extract the BSON tags and values used by the verified mirror comparison.
fn query_value(value: Option<&Bson>) -> Option<ProfileQueryValue<'_>> {
    match value {
        Some(Bson::String(value)) => Some(ProfileQueryValue::Text(value)),
        Some(Bson::Int64(value)) => Some(ProfileQueryValue::Int64(*value)),
        Some(Bson::Null) => Some(ProfileQueryValue::Null),
        _ => None,
    }
}

// formal: core — Project each BSON mirror and apply the verified comparison to all fields. | rules::profile_query_fields_match
pub fn require_aggregate_mirrors<T>(
    document: &Document,
    input: &ProfileDocumentInput<'_, T>,
) -> Result<(), ProfileStoreError> {
    let visibility = record_bson(&input.visibility).map_err(ProfileStoreError::Corrupt)?;
    let draft_version = signed(input.draft_version, "profile draft version")
        .map_err(|error| ProfileStoreError::Corrupt(format!("{} {error}", input.kind)))?;
    let uses_count = signed(input.uses_count, "profile use count")
        .map_err(|error| ProfileStoreError::Corrupt(format!("{} {error}", input.kind)))?;
    let Some(visibility) = query_value(Some(&visibility)) else {
        return Err(ProfileStoreError::Corrupt(format!(
            "{} profile query fields disagree with its aggregate",
            input.kind
        )));
    };
    use ProfileQueryValue::{Int64, Null, Text};
    let fields = [
        ("_id", Text(input.id)),
        ("owner", Text(input.owner.as_str())),
        ("name", Text(input.name)),
        ("description", Text(input.description)),
        ("visibility", visibility),
        ("kind", Text(input.kind)),
        ("uses_count", Int64(uses_count)),
        ("draft_version", Int64(draft_version)),
        ("updated_at", Text(input.updated_at)),
        (
            "retired_at",
            input.retired_at.map_or(Null, |stamp| Text(stamp)),
        ),
    ];
    let pairs = fields.map(|(field, expected)| (query_value(document.get(field)), expected));
    if !profile_query_fields_match(&pairs) {
        return Err(ProfileStoreError::Corrupt(format!(
            "{} profile query fields disagree with its aggregate",
            input.kind
        )));
    }
    Ok(())
}
