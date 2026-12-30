//! Compare query fields with the decoded profile aggregate.

use layer2_core::profiles::ProfileStoreError;
use mongodb::bson::Document;

use crate::store::{
    profile_documents::ProfileDocumentInput,
    sandbox_mongo::{i64_field_matches, nullable, record_bson, signed, string_field_matches},
};

pub(in crate::store) fn require_aggregate_mirrors<T>(
    document: &Document,
    input: &ProfileDocumentInput<'_, T>,
) -> Result<(), ProfileStoreError> {
    let visibility = record_bson(&input.visibility).map_err(ProfileStoreError::Corrupt)?;
    let draft_version = signed(input.draft_version, "profile draft version")
        .map_err(|error| ProfileStoreError::Corrupt(format!("{} {error}", input.kind)))?;
    let uses_count = signed(input.uses_count, "profile use count")
        .map_err(|error| ProfileStoreError::Corrupt(format!("{} {error}", input.kind)))?;
    if !string_field_matches(document, "_id", input.id)
        || !string_field_matches(document, "owner", input.owner.as_str())
        || !string_field_matches(document, "name", input.name)
        || !string_field_matches(document, "description", input.description)
        || document.get("visibility") != Some(&visibility)
        || !string_field_matches(document, "kind", input.kind)
        || !i64_field_matches(document, "uses_count", uses_count)
        || !i64_field_matches(document, "draft_version", draft_version)
        || !string_field_matches(document, "updated_at", input.updated_at)
        || document.get("retired_at") != Some(&nullable(input.retired_at))
    {
        return Err(ProfileStoreError::Corrupt(format!(
            "{} profile query fields disagree with its aggregate",
            input.kind
        )));
    }
    Ok(())
}
