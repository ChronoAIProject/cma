//! Read the lane pointer and stream the targets of a requested image.

use mongodb::{
    bson::{doc, Document},
    Cursor,
};
use serde::de::DeserializeOwned;

use super::{
    lane_release_bson::decode_pool_lane_release,
    target_bson::{decode_pool_target, WarmPoolTargetDoc},
    PoolsStore,
};
use crate::warm_pool::WarmPoolLane;

/// A lane or target could not be read for writable shape selection.
#[derive(Debug, thiserror::Error)]
pub enum PoolWritableShapeError {
    #[error(transparent)]
    Mongo(#[from] mongodb::error::Error),
    #[error("invalid pool field {0}")]
    Invalid(&'static str),
}

/// An ordered stream of matching targets. Decode only the rows the caller reads.
pub struct NativeWritableShapeTargets {
    cursor: Cursor<Document>,
}

impl NativeWritableShapeTargets {
    /// Read the next target with the caller's concrete provider types.
    // formal: blocked — Decode only the next row of the original image query. | mongodb::Cursor and serde::Deserialize | Cursor::advance supplies exhaustion or the next BSON row. decode_pool_target returns the original provider fields or first invalid field. | writable_shape_cursor_preserves_its_selection_and_refusal_order
    pub async fn next_target<Configuration, Binding>(
        &mut self,
    ) -> Result<Option<WarmPoolTargetDoc<Configuration, Binding>>, PoolWritableShapeError>
    where
        Configuration: DeserializeOwned,
        Binding: DeserializeOwned,
    {
        if !self.cursor.advance().await? {
            return Ok(None);
        }
        let raw = self.cursor.deserialize_current()?;
        decode_pool_target(&raw)
            .map(Some)
            .map_err(|error| PoolWritableShapeError::Invalid(error.0))
    }
}

impl PoolsStore {
    /// Capture the selected default and open the image query after decoding the lane.
    // formal: blocked — Read the named lane first and open the cursor for the original image. | mongodb::Collection and BSON | native_lane reads the exact key and decode_pool_lane_release preserves the first invalid field; the image query supplies the original image unchanged. | writable_shape_cursor_preserves_its_selection_and_refusal_order
    pub async fn native_writable_shape_targets(
        &self,
        lane: WarmPoolLane,
        image: &str,
    ) -> Result<(Option<String>, NativeWritableShapeTargets), PoolWritableShapeError> {
        let selected_id = self
            .native_lane(lane)
            .await?
            .map(|raw| {
                decode_pool_lane_release(&raw)
                    .map_err(|error| PoolWritableShapeError::Invalid(error.0))
            })
            .transpose()?
            .and_then(|doc| doc.release.active_default_pool_id);
        let cursor = self.native_targets().find(doc! {"image": image}).await?;
        Ok((selected_id, NativeWritableShapeTargets { cursor }))
    }
}
