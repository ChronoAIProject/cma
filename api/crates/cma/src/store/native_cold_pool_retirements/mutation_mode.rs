use std::time::Duration;

use layer2_core::StoreError;
use layer3_adapter::{agent_sandbox::NativePoolBinding, HomeVolumeScope};
use mongodb::{
    bson::{self, doc, Document},
    options::{ReadConcern, ReadPreference, SelectionCriteria},
};
use serde::Deserialize;

use super::{malformed, unavailable, MongoColdPoolRetirements, VERSION};

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum MutationMode {
    Discovery {},
    OnePair {
        config_sha256: String,
        pool_uid: String,
        template_uid: String,
    },
    AllEligible {},
}

impl MutationMode {
    pub(crate) fn allows(&self, binding: &NativePoolBinding) -> bool {
        match self {
            Self::Discovery {} => false,
            Self::OnePair {
                config_sha256,
                pool_uid,
                template_uid,
            } => {
                config_sha256 == &binding.config_sha256
                    && pool_uid == &binding.uid
                    && template_uid == &binding.template_uid
            }
            Self::AllEligible {} => true,
        }
    }

    pub(super) fn due_filter(&self) -> Option<Document> {
        match self {
            Self::Discovery {} => None,
            Self::OnePair {
                config_sha256,
                pool_uid,
                template_uid,
            } => Some(doc! {
                "_id.config_sha256": config_sha256, "_id.pool_uid": pool_uid,
                "binding.template_uid": template_uid,
            }),
            Self::AllEligible {} => Some(doc! {"_id.pool_uid": {"$exists":true}}),
        }
    }
}

impl MongoColdPoolRetirements {
    pub(crate) async fn mutation_mode(
        &self,
        scope: Option<&HomeVolumeScope>,
    ) -> Result<MutationMode, StoreError> {
        let Some(scope) = scope else {
            return Ok(MutationMode::Discovery {});
        };
        let scope = bson::serialize_to_bson(scope).map_err(|_| malformed())?;
        // The primary must see revocation acknowledged before this read, even
        // when another replica's worker is resuming the retirement.
        let row = self
            .rows
            .find_one(doc! {"_id": {"mutation_scope": scope}})
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(Duration::from_secs(2))
            .await
            .map_err(|_| unavailable("read cold pool mutation authority"))?;
        let Some(row) = row else {
            return Ok(MutationMode::Discovery {});
        };
        let mode = row
            .get_document("authorization")
            .ok()
            .filter(|_| matches!(row.get_i64("document_schema_version"), Ok(VERSION)))
            .and_then(|value| bson::deserialize_from_document(value.clone()).ok());
        if mode.is_none() {
            tracing::warn!("invalid cold pool mutation authority, running discovery only");
        }
        Ok(mode.unwrap_or(MutationMode::Discovery {}))
    }
}
