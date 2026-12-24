//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) const QUERY_TIME: Duration = Duration::from_secs(3);

pub(super) fn capacity_key() -> Document {
    doc! {"_id":{"scope":"registration_capacity"}}
}

pub(super) fn registration_key(subject: &SubjectId) -> Document {
    doc! {"_id":{"scope":"registration","subject":subject.as_str()}}
}

pub(crate) fn registration_count(document: &Document) -> Result<u64, StoreError> {
    super::super::sandbox_mongo::require_version(document).map_err(StoreError::Malformed)?;
    let unsigned = |field| match document.get(field) {
        Some(Bson::Int32(value)) => u64::try_from(*value).ok(),
        Some(Bson::Int64(value)) => u64::try_from(*value).ok(),
        _ => None,
    };
    unsigned("activated_at")
        .ok_or_else(|| StoreError::Malformed("registration activation is invalid".into()))?;
    unsigned("count").ok_or_else(|| StoreError::Malformed("registration count is invalid".into()))
}

/// Presence is conservative even for an unreadable receipt: it cannot grant
/// access to the reserve by masquerading as an existing consumer.
pub(crate) async fn is_public(
    admissions: &Collection<Document>,
    owner: &SubjectId,
    session: Option<&mut ClientSession>,
) -> Result<bool, mongodb::error::Error> {
    let query = admissions
        .find_one(registration_key(owner))
        .projection(doc! {"_id":1});
    let receipt = match session {
        Some(session) => query.session(session).await?,
        None => query.await?,
    };
    Ok(receipt.is_some())
}

pub(super) fn unavailable(message: &str) -> StoreError {
    StoreError::Unavailable(message.into())
}
