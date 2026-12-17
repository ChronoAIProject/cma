//! Keep the optional override on the existing owner fence. Old writers only
//! increment that fence, and account erasure already owns the whole row.

use layer2_core::{
    platform_service::{SandboxQuotaOverride, SandboxQuotaStore, MAX_OWNER_QUOTA_REVISION},
    StoreError, SubjectId,
};
use mongodb::bson::{doc, Bson, Document};

use super::{is_duplicate_key, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

fn decode(row: Option<&Document>) -> Result<SandboxQuotaOverride, StoreError> {
    let invalid = || StoreError::Malformed("invalid Sandbox quota".into());
    let Some(value) = row.and_then(|row| row.get("owner_quota")) else {
        return Ok(SandboxQuotaOverride::default());
    };
    let document = value.as_document().ok_or_else(invalid)?;
    let revision = document.get_i64("revision").map_err(|_| invalid())?;
    if document.len() != 2 || !(1..=MAX_OWNER_QUOTA_REVISION as i64).contains(&revision) {
        return Err(invalid());
    }
    let limit = match document.get("limit") {
        Some(Bson::Null) => None,
        Some(Bson::Int32(value)) => Some(u16::try_from(*value).map_err(|_| invalid())?),
        _ => return Err(invalid()),
    };
    Ok(SandboxQuotaOverride {
        revision: revision as u64,
        limit,
    })
}

fn unavailable(error: mongodb::error::Error) -> StoreError {
    StoreError::Unavailable(error.to_string())
}

impl MongoSandboxStore {
    async fn quota_override(&self, owner: &SubjectId) -> Result<SandboxQuotaOverride, StoreError> {
        let row = self
            .sandbox_admissions
            .find_one(doc! { "_id": owner.as_str() })
            .projection(doc! { "owner_quota": 1 })
            .await
            .map_err(unavailable)?;
        decode(row.as_ref())
    }
}

pub(super) fn fenced_quota(
    row: Option<&Document>,
) -> Result<SandboxQuotaOverride, super::AdmissionError> {
    decode(row).map_err(|error| {
        super::AdmissionError::Domain(super::SandboxStoreError::Corrupt(error.to_string()))
    })
}

#[async_trait::async_trait]
impl SandboxQuotaStore for MongoSandboxStore {
    async fn read_quota(
        &self,
        owner: &SubjectId,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        let quota = self.quota_override(owner).await?;
        let public = self
            .public_owner_sandbox_limit(owner, None)
            .await
            .map_err(unavailable)?;
        Ok((quota, public))
    }

    async fn change_quota(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        limit: Option<u16>,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        let (current, public) = self.read_quota(owner).await?;
        let conflict = |actual| StoreError::RevisionConflict {
            expected: expected_revision,
            actual,
        };
        if current.revision != expected_revision {
            return Err(conflict(current.revision));
        }
        if expected_revision >= MAX_OWNER_QUOTA_REVISION {
            return Err(StoreError::Malformed(
                "Sandbox quota revision exhausted".into(),
            ));
        }
        let revision = expected_revision + 1;
        let mut filter = doc! { "_id": owner.as_str() };
        if expected_revision == 0 {
            filter.insert("owner_quota", doc! { "$exists": false });
        } else {
            filter.insert("owner_quota.revision", expected_revision as i64);
        }
        let result = self.sandbox_admissions.update_one(
            filter,
            doc! {
                "$setOnInsert": { "document_schema_version": DOCUMENT_SCHEMA_VERSION },
                "$inc": { "fence": 1_i64 },
                "$set": { "owner_quota": { "revision": revision as i64, "limit": limit.map(i32::from) } },
            },
        ).upsert(expected_revision == 0).await;
        match result {
            Ok(result) if result.matched_count == 1 || result.upserted_id.is_some() => {
                Ok((SandboxQuotaOverride { revision, limit }, public))
            }
            Err(error) if !is_duplicate_key(&error) => Err(unavailable(error)),
            _ => Err(conflict(self.quota_override(owner).await?.revision)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_quotas_accept_legacy_fences_and_preserve_zero_and_clear() {
        for row in [None, Some(doc! { "fence": 123_i64 })] {
            assert_eq!(
                decode(row.as_ref()).unwrap(),
                SandboxQuotaOverride::default()
            );
        }
        for limit in [Some(0_u16), Some(u16::MAX), None] {
            let row = doc! { "owner_quota": { "revision": 5_i64, "limit": limit.map(i32::from) } };
            assert_eq!(
                decode(Some(&row)).unwrap(),
                SandboxQuotaOverride { revision: 5, limit }
            );
        }
    }

    #[test]
    fn sandbox_quotas_refuse_corrupt_or_unknown_values_instead_of_using_defaults() {
        for quota in [
            Bson::Null,
            Bson::Document(doc! {"revision": 1_i64}),
            Bson::Document(doc! {"revision": 0_i64, "limit": 0}),
            Bson::Document(doc! {"revision": 1_i64, "limit": -1}),
            Bson::Document(doc! {"revision": 1_i64, "limit": 65536}),
            Bson::Document(doc! {"revision": 1_i64, "limit": "0"}),
            Bson::Document(doc! {"revision": 1_i64, "limit": 0, "unknown": true}),
        ] {
            assert!(matches!(
                decode(Some(&doc! {"owner_quota": quota})),
                Err(StoreError::Malformed(_))
            ));
        }
    }
}
