use super::freeze::MeasuredPublication;
use super::*;
pub(super) use cma_usage::usage_export::measured::repair::MeasuredRepair;

impl CaptureStore {
    pub(crate) async fn repair_measured(
        &self,
        request: &MeasuredRepair,
        apply: bool,
    ) -> Result<bool, SandboxStoreError> {
        let key = request.key(&self.config.namespace).map_err(format_error)?;
        if self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&key),"complete":true})
            .await
            .map_err(unavailable)?
            .is_some()
        {
            return Ok(true);
        }
        let stream_key = keys::stream(&self.config.namespace, &request.source_stream);
        if !apply {
            let row = self
                .collection(INVENTORY)
                .find_one(doc! {"_id":keys::id(&stream_key)})
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?;
            self.repair_publication(&MeasuredStream::read(&row).map_err(format_error)?, request)
                .await?;
            return Ok(false);
        }
        self.collection(INVENTORY)
            .update_one(
                doc! {"_id":keys::id(&key)},
                doc! {"$setOnInsert":{
                "document_schema_version":1_i64,"record":encode(request)?,"complete":false}},
            )
            .upsert(true)
            .await
            .map_err(unavailable)?;
        let lease = self
            .claim_measured(&stream_key)
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        let result = async {
            let publication = self.repair_publication(&lease.stream,request).await?;
            transaction::run(self,(self,&lease,&publication,&key), |&(store,lease,publication,key),session| Box::pin(async move {
                use TransactionEventError::{Domain,Driver};
                let row = store.collection(INVENTORY).find_one(doc! {"_id":keys::id(key)})
                    .session(&mut *session).await.map_err(Driver)?.ok_or_else(|| Domain(corrupt()))?;
                if row.get_bool("complete").map_err(|_| Domain(corrupt()))? { return Ok(true); }
                store.fence_measured(session,lease).await?;
                // A repair recomputes retained evidence without a fresh source read.
                // Keep the request pending while an authoritative refresh hold exists.
                if store.collection(INVENTORY).find_one(doc! {"_id":keys::id(&keys::hold(&lease.stream.id, publication.manifest.input.minute))})
                    .session(&mut *session).await.map_err(Driver)?.is_some() {
                    return Ok(false);
                }
                store.publish_fenced(session,lease,publication,"algorithm_correction",false).await?;
                let matched = store.collection(INVENTORY).update_one(doc! {"_id":keys::id(key),"complete":false},
                    doc! {"$set":{"complete":true,"result_manifest":&publication.digest}})
                    .session(session).await.map_err(Driver)?.matched_count;
                if matched != 1 { return Err(Domain(SandboxStoreError::Conflict)); }
                Ok(true)
            })).await
        }.await;
        let release = self.release_measured(&lease).await;
        let complete = result?;
        release?;
        Ok(complete)
    }

    async fn repair_publication(
        &self,
        stream: &MeasuredStream,
        request: &MeasuredRepair,
    ) -> Result<MeasuredPublication, SandboxStoreError> {
        let row = self
            .collection(EVIDENCE)
            .find_one(doc! {"_id":format!("measured:{}:{}",stream.id,request.evidence_digest)})
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let bytes = row.get_binary_generic("manifest").map_err(unavailable)?;
        let retained = request.read_manifest(stream, bytes).map_err(format_error)?;
        let head: FactHead = decode(
            &self
                .collection(INVENTORY)
                .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,request.minute))})
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?,
        )?;
        retained
            .publication(head)
            .map_err(format_error)?
            .ok_or(SandboxStoreError::Conflict)
    }
}
