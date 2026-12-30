//! Serialize inactivity admission with changes to the Platform settings singleton.

use cma_kit_mongo::signed;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::platform_service::StoredPlatformSettings;
use crate::rules::{inactivity_fence_action, settings_fence_matched, InactivityFenceAction};

use super::{admission::SettingsAdmission, read_settings, SETTINGS_ID};

#[derive(Debug)]
pub enum FenceError {
    Driver(mongodb::error::Error),
    Corrupt(String),
    Conflict,
}

impl SettingsAdmission {
    // formal: blocked — MongoDB reads and fences the singleton in the caller's session. | rules::inactivity_fence_action, rules::settings_fence_matched, cma_kit_mongo::integer::signed_value
    pub async fn fence_inactivity<R>(
        &self,
        collection: &Collection<Document>,
        session: &mut ClientSession,
        missing: R,
        refusal: impl FnOnce(&StoredPlatformSettings) -> Option<R>,
    ) -> Result<Option<R>, FenceError> {
        let row = collection
            .find_one(doc! {"_id": SETTINGS_ID})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        let observed = row
            .map(|row| {
                let stored = read_settings(row, self.require_current)
                    .map_err(|error| FenceError::Corrupt(error.to_string()))?;
                Ok((stored.revision, refusal(&stored)))
            })
            .transpose()?;
        let revision = match inactivity_fence_action(observed, missing) {
            InactivityFenceAction::Refuse(refusal) => return Ok(Some(refusal)),
            InactivityFenceAction::Fence(revision) => revision,
        };
        let revision =
            signed(revision, "inactivity settings revision").map_err(FenceError::Corrupt)?;
        let result = collection
            .update_one(
                doc! {
                    "_id": SETTINGS_ID, "document_schema_version": self.version,
                    "revision": revision,
                },
                doc! {"$inc": {"inactivity_admission_fence": 1_i64}},
            )
            .session(session)
            .await
            .map_err(FenceError::Driver)?;
        if !settings_fence_matched(result.matched_count) {
            return Err(FenceError::Conflict);
        }
        Ok(None)
    }
}
