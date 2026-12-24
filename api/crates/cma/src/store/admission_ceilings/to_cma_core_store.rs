//! Definitions that move to `cma-core-store`.

use super::*;

/// Parse the same settings document already read by every admission snapshot.
/// Missing additive state is open; corrupt or unsupported state fails closed.
pub(crate) fn from_document(document: &Document) -> Result<AdmissionCeilingsState, StoreError> {
    super::super::sandbox_mongo::require_version(document).map_err(StoreError::Malformed)?;
    let control = match document.get("admission_ceilings") {
        None => AdmissionCeilingsState::default(),
        Some(Bson::Document(value)) => mongodb::bson::deserialize_from_document(value.clone())
            .map_err(|_| StoreError::Malformed("stored admission ceilings is invalid".into()))?,
        Some(_) => {
            return Err(StoreError::Malformed(
                "stored admission ceilings is not a document".into(),
            ))
        }
    };
    control.validate()?;
    Ok(control)
}
