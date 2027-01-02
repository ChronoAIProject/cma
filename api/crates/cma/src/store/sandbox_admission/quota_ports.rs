//! Bind owner quota storage to CMA's existing Sandbox collections.

use std::num::NonZeroU16;

use cma_usage::sandbox_owner_quota::{self, OwnerQuotaStore, PublicOwnerCohort};
use layer2_core::{
    platform_service::{SandboxQuotaOverride, SandboxQuotaStore},
    StoreError, SubjectId,
};
use mongodb::{bson::Document, error::Error, ClientSession, Collection};

use super::{AdmissionError, MongoSandboxStore, SandboxStoreError, DOCUMENT_SCHEMA_VERSION};

struct ApplicationPublicOwnerCohort;

#[async_trait::async_trait]
impl PublicOwnerCohort for ApplicationPublicOwnerCohort {
    // formal: blocked — Read the original registration document on the supplied MongoDB session when sandbox_owner_quota_read_cohort selects it. | sandbox_quotas_share_the_admission_fence_across_replicas
    async fn is_public(
        &self,
        admissions: &Collection<Document>,
        owner: &SubjectId,
        session: Option<&mut ClientSession>,
    ) -> Result<bool, Error> {
        crate::store::registration_capacity::is_public(admissions, owner, session).await
    }
}

impl MongoSandboxStore {
    // formal: no decision — Assign the supplied public owner limit to the store.
    pub(crate) fn with_public_owner_sandbox_limit(mut self, limit: Option<NonZeroU16>) -> Self {
        self.public_owner_sandbox_limit = limit;
        self
    }

    // formal: no decision — Pass the configured owner fence collection and public cohort reader into Usage.
    fn owner_quotas(&self) -> OwnerQuotaStore<'_, ApplicationPublicOwnerCohort> {
        OwnerQuotaStore {
            admissions: &self.sandbox_admissions,
            public_limit: self.public_owner_sandbox_limit,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            cohort: &ApplicationPublicOwnerCohort,
        }
    }

    // formal: blocked — Use the original MongoDB owner and optional session for sandbox_owner_quota_public_limit. | sandbox_quotas_share_the_admission_fence_across_replicas
    pub(in crate::store) async fn public_owner_sandbox_limit(
        &self,
        owner: &SubjectId,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<u16>, Error> {
        self.owner_quotas().public_owner_limit(owner, session).await
    }
}

// formal: blocked — Map corruption from sandbox_owner_quota_decode on the actual fenced MongoDB document to the original admission error. | admission_fence_reports_malformed_quota_as_corrupt
pub(super) fn fenced_quota(row: Option<&Document>) -> Result<SandboxQuotaOverride, AdmissionError> {
    sandbox_owner_quota::decode(row)
        .map_err(|error| AdmissionError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

#[async_trait::async_trait]
impl SandboxQuotaStore for MongoSandboxStore {
    // formal: blocked — Read the exact owner fence and registration document through sandbox_owner_quota_decode. | sandbox_quotas_share_the_admission_fence_across_replicas
    async fn read_quota(
        &self,
        owner: &SubjectId,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        self.owner_quotas().read_quota(owner).await
    }

    // formal: blocked — Apply sandbox_owner_quota_write to the original owner fence using the actual requested revision and limit. | sandbox_quotas_share_the_admission_fence_across_replicas
    async fn change_quota(
        &self,
        owner: &SubjectId,
        expected_revision: u64,
        limit: Option<u16>,
    ) -> Result<(SandboxQuotaOverride, Option<u16>), StoreError> {
        self.owner_quotas()
            .change_quota(owner, expected_revision, limit)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn admission_fence_reports_malformed_quota_as_corrupt() {
        let row = doc! {"owner_quota": {"revision": 0_i64, "limit": 1_i32}};
        let expected = StoreError::Malformed("invalid Sandbox quota".into()).to_string();
        assert!(matches!(
            fenced_quota(Some(&row)),
            Err(AdmissionError::Domain(SandboxStoreError::Corrupt(message))) if message == expected
        ));
    }
}
