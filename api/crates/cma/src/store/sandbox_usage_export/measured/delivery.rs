use super::*;
use cma_usage::usage_export::measured::delivery_index::{
    delivery_page, delivery_prefix, DeliveryIndex,
};
use futures_util::TryStreamExt;

impl CaptureStore {
    pub(in crate::store::sandbox_usage_export) async fn measured_delivery_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        let prefix = delivery_prefix(&self.config.namespace);
        let mut cursor = self
            .collection(INVENTORY)
            .find(delivery_page(&prefix, after).map_err(format_error)?)
            .sort(doc! {"_id":1})
            .limit(32)
            .await
            .map_err(unavailable)?;
        let mut result = Vec::new();
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            let index = DeliveryIndex::read(&row, &prefix).map_err(format_error)?;
            let metadata = self
                .collection(INVENTORY)
                .find_one(doc! {"_id":keys::id(&keys::stream(&self.config.namespace, index.source_stream))})
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?;
            if !index.matches_stream(&MeasuredStream::read(&metadata).map_err(format_error)?) {
                return Err(corrupt());
            }
            result.push(index.stream.to_owned());
        }
        Ok(result)
    }
}
