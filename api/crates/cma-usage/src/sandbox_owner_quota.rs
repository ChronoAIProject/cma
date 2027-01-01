//! Store quota overrides on the existing owner admission fence.

use std::num::NonZeroU16;

use cma_kit_mongo::transactions::is_duplicate_key;
use cma_platform::platform_service::SandboxQuotaOverride;
use cma_types::{StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use crate::measured_ledger_rules::measured_ledger_interval_claim;
use crate::sandbox_owner_quota_rules::{
    sandbox_owner_quota_decode, sandbox_owner_quota_public_limit, sandbox_owner_quota_read_cohort,
    sandbox_owner_quota_write, OwnerQuotaField, OwnerQuotaLimitField, OwnerQuotaWrite,
};

// formal: core — Decode the actual BSON widths, field cardinality and quota values before accepting the owner override. | sandbox_owner_quota_rules::sandbox_owner_quota_decode
pub fn decode(row: Option<&Document>) -> Result<SandboxQuotaOverride, StoreError> {
    let field = match row.and_then(|row| row.get("owner_quota")) {
        None => OwnerQuotaField::Missing,
        Some(Bson::Document(document)) => OwnerQuotaField::Present {
            fields: document.len(),
            revision: document.get_i64("revision").ok(),
            limit: match document.get("limit") {
                Some(Bson::Null) => OwnerQuotaLimitField::Cleared,
                Some(Bson::Int32(value)) => OwnerQuotaLimitField::Integer(*value),
                _ => OwnerQuotaLimitField::Invalid,
            },
        },
        Some(_) => OwnerQuotaField::Invalid,
    };
    sandbox_owner_quota_decode(field)
        .ok_or_else(|| StoreError::Malformed("invalid Sandbox quota".into()))
}

#[async_trait::async_trait]
pub trait PublicOwnerCohort: Sync {
    async fn is_public(
        &self,
        admissions: &Collection<Document>,
        owner: &SubjectId,
        session: Option<&mut ClientSession>,
    ) -> Result<bool, mongodb::error::Error>;
}

pub struct OwnerQuotaStore<'a, P> {
    pub admissions: &'a Collection<Document>,
    pub public_limit: Option<NonZeroU16>,
    pub schema_version: i64,
    pub cohort: &'a P,
}

impl<P: PublicOwnerCohort> OwnerQuotaStore<'_, P> {
    // formal: core — Read the actual public registration only for a configured limit and apply the proved original limit. | sandbox_owner_quota_rules::sandbox_owner_quota_public_limit
    pub async fn public_owner_limit(
        &self,
        owner: &SubjectId,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<u16>, mongodb::error::Error> {
        let limit = self.public_limit.map(NonZeroU16::get);
        let public = sandbox_owner_quota_read_cohort(limit)
            && self
                .cohort
                .is_public(self.admissions, owner, session)
                .await?;
        Ok(sandbox_owner_quota_public_limit(limit, public))
    }

    // formal: core — Decode the quota from the original owner fence point read. | sandbox_owner_quota_rules::sandbox_owner_quota_decode
    async fn quota_override(&self, owner: &SubjectId) -> Result<SandboxQuotaOverride, StoreError> {
        let row = self
            .admissions
            .find_one(doc! { "_id": owner.as_str() })
            .projection(doc! { "owner_quota": 1 })
            .await
            .map_err(|error| StoreError::Unavailable(error.to_string()))?;
        decode(row.as_ref())
    }

    // formal: core — Read the proved quota before the MongoDB public-cohort lookup and return both exact results. | sandbox_owner_quota_rules::sandbox_owner_quota_public_limit
    pub async fn read_quota(
        &self,
        owner: &SubjectId,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        let quota = self.quota_override(owner).await?;
        let public = self
            .public_owner_limit(owner, None)
            .await
            .map_err(|error| StoreError::Unavailable(error.to_string()))?;
        Ok((quota, public))
    }

    // formal: core — Use the proved revision decision and actual MongoDB acknowledgement on the owner fence. | sandbox_owner_quota_rules::sandbox_owner_quota_write
    pub async fn change_quota(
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
        let mut filter = doc! { "_id": owner.as_str() };
        let (revision, upsert) =
            match sandbox_owner_quota_write(current.revision, expected_revision) {
                OwnerQuotaWrite::Conflict { actual } => return Err(conflict(actual)),
                OwnerQuotaWrite::Exhausted => {
                    return Err(StoreError::Malformed(
                        "Sandbox quota revision exhausted".into(),
                    ))
                }
                OwnerQuotaWrite::First { revision } => {
                    filter.insert("owner_quota", doc! { "$exists": false });
                    (revision, true)
                }
                OwnerQuotaWrite::Existing {
                    old_revision,
                    revision,
                } => {
                    filter.insert("owner_quota.revision", old_revision);
                    (revision, false)
                }
            };
        let result = self.admissions.update_one(
            filter,
            doc! {
                "$setOnInsert": { "document_schema_version": self.schema_version },
                "$inc": { "fence": 1_i64 },
                "$set": { "owner_quota": { "revision": revision as i64, "limit": limit.map(i32::from) } },
            },
        ).upsert(upsert).await;
        match result {
            Ok(result)
                if measured_ledger_interval_claim(
                    result.matched_count,
                    result.upserted_id.is_some(),
                ) =>
            {
                Ok((SandboxQuotaOverride { revision, limit }, public))
            }
            Err(error) if !is_duplicate_key(&error) => {
                Err(StoreError::Unavailable(error.to_string()))
            }
            _ => Err(conflict(self.quota_override(owner).await?.revision)),
        }
    }
}
