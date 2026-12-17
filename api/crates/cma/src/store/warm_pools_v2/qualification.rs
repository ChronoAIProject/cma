//! The stored target document as bytes (`qualification-hooks` builds only).
use mongodb::bson::{doc, RawDocumentBuf};

use super::{MongoWarmPoolV2Store, WarmPoolV2StoreError};

impl MongoWarmPoolV2Store {
    /// The target document exactly as the server returned it, or `None` when
    /// absent. Qualification evidence compares these bytes, never a decoding.
    pub(crate) async fn target_document_bytes(
        &self,
        pool_id: &str,
    ) -> Result<Option<Vec<u8>>, WarmPoolV2StoreError> {
        let raw = self
            .targets
            .clone_with_type::<RawDocumentBuf>()
            .find_one(doc! { "_id": pool_id })
            .await?;
        Ok(raw.map(RawDocumentBuf::into_bytes))
    }
}
