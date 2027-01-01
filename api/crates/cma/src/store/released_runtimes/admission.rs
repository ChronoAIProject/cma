//! Deterministic multi-member write admission for released-runtime fencing.
use std::collections::BTreeSet;

use crate::store::transaction_terminal::GuardedSession;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime};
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
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
        let refs: Vec<&str> = members.iter().map(String::as_str).collect();
        admit_session_members(
            self.database.client(),
            ownership.and_then(MongoAgentOwnership::member_admission),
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
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError> {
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

    /// Read-only estimate of how long until the writer cohort can satisfy `fence_operator`,
    /// or `None` when the cohort is already settled and eligible to fence.
    #[cfg(feature = "qualification-hooks")]
    pub(crate) async fn operator_cohort_wait(
        &self,
        lane: layer2_core::released_runtime::ReleasedLane,
    ) -> Result<Option<std::time::Duration>, SandboxStoreError> {
        use std::collections::BTreeMap;
        use std::time::Duration;

        use mongodb::bson::Document;

        use super::writers::{corrupt, Writer, RELEASE_SETTLE};

        const POLL: Duration = Duration::from_millis(500);
        const SETTLE_SLACK_MS: u64 = 50;

        let now = self.server_now().await?;
        let Some(coordination) = self
            .coordination()
            .find_one(doc! {
                "_id": self.coordination_id(),
                "document_schema_version": super::SCHEMA_VERSION,
            })
            .await
            .map_err(unavailable)?
        else {
            return Ok(Some(POLL));
        };
        if let Some(remaining) = coordination
            .get_document("leaders")
            .and_then(|leaders| leaders.get_document(super::lane_key(lane)))
            .and_then(|leader| leader.get_datetime("expires_at"))
            .ok()
            .and_then(|expires_at| {
                u64::try_from(expires_at.timestamp_millis().saturating_sub(now)).ok()
            })
            .filter(|&ms| ms > 0)
        {
            return Ok(Some(Duration::from_millis(
                remaining.saturating_add(SETTLE_SLACK_MS),
            )));
        }
        let writers: BTreeMap<String, Writer> = mongodb::bson::deserialize_from_document(
            coordination
                .get_document("writers")
                .map_err(corrupt)?
                .clone(),
        )
        .map_err(corrupt)?;
        let members: Vec<Document> = members_collection(&self.database)
            .find(doc! {"expires_at": {"$gt": DateTime::from_millis(now)}})
            .limit(MAX_WRITERS + 1)
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        if members.is_empty() || members.len() as i64 > MAX_WRITERS {
            return Ok(Some(POLL));
        }
        let first = members[0].get_str("_id").map_err(corrupt)?;
        let Some(first_writer) = writers.get(first) else {
            return Ok(Some(POLL));
        };
        let build = first_writer.build_digest.as_str();
        let mut live = writers
            .iter()
            .filter(|(_, writer)| {
                writer.expires_at.timestamp_millis() > now
                    || writer
                        .boot_effect_until
                        .is_some_and(|until| until.timestamp_millis() > now)
            })
            .collect::<BTreeMap<_, _>>();
        let mut pods = BTreeSet::new();
        let settle_ms = i64::try_from(RELEASE_SETTLE.as_millis()).unwrap_or(i64::MAX);
        let mut wait_ms: u64 = 0;
        for member in &members {
            let id = member.get_str("_id").map_err(corrupt)?.to_owned();
            let Some(writer) = live.remove(&id) else {
                return Ok(Some(POLL));
            };
            if member.get_bool("draining").map_err(corrupt)?
                || member.get_i64("protocol").map_err(corrupt)?
                    != i64::from(layer2_core::agent_ownership::PROTOCOL_VERSION)
                || writer.build_digest != build
                || !pods.insert(&writer.pod_uid)
            {
                return Ok(Some(POLL));
            }
            let Some(since) = writer.ready_since else {
                return Ok(Some(POLL));
            };
            let elapsed = now.saturating_sub(since.timestamp_millis());
            if elapsed < settle_ms {
                let remaining = u64::try_from(settle_ms.saturating_sub(elapsed)).unwrap_or(0);
                wait_ms = wait_ms.max(remaining);
            }
        }
        if !live.is_empty() {
            return Ok(Some(POLL));
        }
        Ok((wait_ms > 0).then(|| Duration::from_millis(wait_ms.saturating_add(SETTLE_SLACK_MS))))
    }
}
