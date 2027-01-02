use super::*;
use cma_usage::delivery_sweep::DeliveryMember;
use futures_util::TryStreamExt;

impl CaptureStore {
    // formal: blocked — Read the bounded measured inventory key range. | MongoDB ordered find and BSON | The typed key supplies the paging coordinate. | typed_metadata_pages_use_id_index_and_never_decode_allocated_or_transport_records
    pub(in crate::store::sandbox_usage_export) async fn measured_delivery_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        let prefix = keys::prefix("delivery", &self.config.namespace);
        let after = (!after.is_empty()).then(|| format!("{prefix}{after}"));
        let mut cursor = self
            .collection(INVENTORY)
            .find(keys::page(&prefix, after.as_deref())?)
            .sort(doc! {"_id":1})
            .limit(32)
            .await
            .map_err(unavailable)?;
        let mut result = Vec::new();
        while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
            let key = keys::key(&row)?.strip_prefix(&prefix).ok_or_else(corrupt)?;
            result.push(key.to_owned());
        }
        Ok(result)
    }

    // formal: blocked — Read and decode the exact measured index and its metadata. | MongoDB and BSON | delivery_visit checks the observed index and backlink. | shared_sender_discovers_measured_backlog_after_capture_stops_and_recovers_lost_reply
    pub(in crate::store::sandbox_usage_export) async fn measured_delivery_member(
        &self,
        stream: &str,
    ) -> Result<DeliveryMember, SandboxStoreError> {
        let prefix = keys::prefix("delivery", &self.config.namespace);
        let expected_key = format!("{prefix}{stream}");
        let Some(row) = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&expected_key)})
            .await
            .map_err(unavailable)?
        else {
            return Ok(DeliveryMember::Missing);
        };
        let indexed_stream = row.get_str("stream_id").map_err(unavailable)?;
        let source = row.get_str("source_stream").map_err(unavailable)?;
        let Some(metadata) = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::stream(&self.config.namespace,source))})
            .await
            .map_err(unavailable)?
        else {
            return Ok(DeliveryMember::Missing);
        };
        let metadata = MeasuredStream::read(&metadata)?;
        Ok(DeliveryMember::Measured {
            schema: row.get_i64("document_schema_version").ok(),
            canonical_stream: uuid(indexed_stream),
            canonical_source: uuid(source),
            key: keys::key(&row)?.to_owned(),
            expected_key,
            stream: indexed_stream.to_owned(),
            source: source.to_owned(),
            metadata_id: metadata.id,
            metadata_source: metadata.source_stream,
            namespace: metadata.namespace,
        })
    }
}
