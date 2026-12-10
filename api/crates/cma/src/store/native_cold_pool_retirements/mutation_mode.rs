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
        let Some(row) = self.linear_authority(scope).await? else {
            return Ok(MutationMode::Discovery {});
        };
        Ok(authority(&row)
            .map(|authority| authority.mode)
            .unwrap_or(MutationMode::Discovery {}))
    }

    pub(super) async fn linear_authority(
        &self,
        scope: &HomeVolumeScope,
    ) -> Result<Option<Document>, StoreError> {
        let id = authority_id(scope)?;
        // The primary must see revocation acknowledged before this read, even
        // when another replica's worker is resuming the retirement.
        self.rows
            .find_one(doc! {"_id": id, "journal_deployment": &self.deployment})
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(Duration::from_secs(2))
            .await
            .map_err(|_| unavailable("read cold pool mutation authority"))
    }
}

pub(super) fn authority_id(scope: &HomeVolumeScope) -> Result<Document, StoreError> {
    scope.validate().map_err(|_| malformed())?;
    Ok(doc! {"mutation_scope":bson::serialize_to_bson(scope).map_err(|_| malformed())?})
}

pub(super) struct Authority<'a> {
    pub epoch: i64,
    pub principal: &'a str,
    pub mode: MutationMode,
}

pub(super) fn authority(row: &Document) -> Option<Authority<'_>> {
    let epoch = row
        .get_i64("authorization_epoch")
        .ok()
        .filter(|epoch| *epoch > 0)?;
    let principal = row
        .get_str("collector_principal")
        .ok()
        .filter(|principal| {
            !principal.is_empty()
                && principal.len() <= 512
                && !principal.chars().any(char::is_control)
        })?;
    if row.get_i64("document_schema_version").ok() != Some(VERSION) {
        return None;
    }
    let mode =
        bson::deserialize_from_document(row.get_document("authorization").ok()?.clone()).ok()?;
    Some(Authority {
        epoch,
        principal,
        mode,
    })
}
