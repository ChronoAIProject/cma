//! Deterministic multi-member write admission for released-runtime fencing.
use std::collections::BTreeSet;

use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use mongodb::ClientSession;
use tokio::time::Instant;

use super::writers::{members_collection, MAX_WRITERS};
use super::{unavailable, MongoReleasedRuntimes};
use crate::store::agent_ownership::admission::{admit_session_members, AdmittedOpenError};
use crate::store::agent_ownership::MongoAgentOwnership;
use crate::store::transaction_terminal::AdmittedTransaction;
use layer2_core::sandbox::store::SandboxStoreError;

impl MongoReleasedRuntimes {
    pub(crate) async fn live_member_ids(&self) -> Result<Vec<String>, SandboxStoreError> {
        let now = self.server_now().await?;
        let mut cursor = members_collection(&self.database)
            .find(doc! {"expires_at": {"$gt": DateTime::from_millis(now)}})
            .projection(doc! {"_id": 1})
            .limit(MAX_WRITERS + 1)
            .await
            .map_err(unavailable)?;
        let mut ids = BTreeSet::new();
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            if let Some(id) = row.get_str("_id").ok().filter(|id| !id.is_empty()) {
                ids.insert(id.to_owned());
            }
        }
        Ok(ids.into_iter().collect())
    }

    pub(crate) async fn admitted_session_for_members(
        &self,
        ownership: Option<&MongoAgentOwnership>,
        members: &[String],
        deadline: Instant,
    ) -> Result<(ClientSession, Option<AdmittedTransaction>), SandboxStoreError> {
        let refs: Vec<&str> = members.iter().map(String::as_str).collect();
        admit_session_members(
            self.database.client(),
            ownership,
            &refs,
            deadline,
            "runtime_release",
        )
        .await
        .map_err(|error| match error {
            AdmittedOpenError::Timeout => SandboxStoreError::Conflict,
            AdmittedOpenError::Driver(error) => unavailable(error),
        })
    }

    #[cfg(feature = "qualification-hooks")]
    pub(crate) async fn admitted_operator_session(
        &self,
        members: &[String],
        deadline: Instant,
    ) -> Result<(ClientSession, Option<AdmittedTransaction>), SandboxStoreError> {
        use std::sync::OnceLock;

        use crate::store::agent_ownership::admission::{
            admit_session_with_permits, MemberAdmission,
        };

        static OPERATOR_ADMISSION: OnceLock<MemberAdmission> = OnceLock::new();
        let refs: Vec<&str> = members.iter().map(String::as_str).collect();
        let permits = OPERATOR_ADMISSION
            .get_or_init(|| MemberAdmission::new(String::new()))
            .admit_members(&refs, deadline, "runtime_release_operator")
            .await
            .map_err(|_| SandboxStoreError::Conflict)?;
        admit_session_with_permits(self.database.client(), permits, deadline)
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => SandboxStoreError::Conflict,
                AdmittedOpenError::Driver(error) => unavailable(error),
            })
    }
}
