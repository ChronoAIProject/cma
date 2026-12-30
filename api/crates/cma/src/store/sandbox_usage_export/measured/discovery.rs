use super::super::evidence_error;
use super::*;
use cma_usage::usage_export::measured::{
    delivery_index::delivery_document,
    discovery::{
        authority_matches, discovery_full_page, initial_authority, initialize_stream,
        source_issuer_matches,
    },
};

impl CaptureStore {
    pub(crate) async fn discover_measured(&self) -> Result<(), SandboxStoreError> {
        let now = super::lease::server_now(self).await?;
        transaction::run(self, (self, now), |&(store, now), session| {
            Box::pin(async move {
                use TransactionEventError::{Domain, Driver};
                let key = keys::prefix("authority", &store.config.namespace);
                let saved = store
                    .collection(INVENTORY)
                    .find_one(doc! {"_id":keys::id(&key)})
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                let mut authority = if let Some(row) = &saved {
                    decode::<Authority>(row).map_err(Domain)?
                } else {
                    initial_authority(&store.config.namespace, &store.config.owner_issuer, now)
                        .map_err(format_error)
                        .map_err(Domain)?
                };
                if !authority_matches(
                    &authority,
                    &store.config.namespace,
                    &store.config.owner_issuer,
                ) {
                    return Err(Domain(corrupt()));
                }
                let mut filter = doc! {"namespace":&authority.namespace};
                if let Some(after) = &authority.after {
                    filter.insert("_id", doc! {"$gt":after});
                }
                let mut cursor = store
                    .collection(STREAMS)
                    .find(filter)
                    .sort(doc! {"_id":1})
                    .limit(32)
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                let mut count = 0;
                while let Some(row) = cursor
                    .next(&mut *session)
                    .await
                    .transpose()
                    .map_err(Driver)?
                {
                    let source = Stream::read(&row).map_err(evidence_error).map_err(Domain)?;
                    if !source_issuer_matches(&authority, &source) {
                        return Err(Domain(corrupt()));
                    }
                    let key = keys::stream(&authority.namespace, &source.id);
                    let after = if store
                        .collection(INVENTORY)
                        .find_one(doc! {"_id":keys::id(&key)})
                        .session(&mut *session)
                        .await
                        .map_err(Driver)?
                        .is_none()
                    {
                        let (after, stream) = initialize_stream(&authority, source)
                            .map_err(format_error)
                            .map_err(Domain)?;
                        store
                            .collection(INVENTORY)
                            .insert_one(stream.document().map_err(format_error).map_err(Domain)?)
                            .session(&mut *session)
                            .await
                            .map_err(Driver)?;
                        store
                            .collection(INVENTORY)
                            .insert_one(delivery_document(
                                &stream.namespace,
                                &stream.id,
                                &stream.source_stream,
                            ))
                            .session(&mut *session)
                            .await
                            .map_err(Driver)?;
                        after
                    } else {
                        source.id
                    };
                    authority.after = Some(after);
                    count += 1;
                }
                if !discovery_full_page(count) {
                    authority.after = None;
                }
                store
                    .collection(INVENTORY)
                    .replace_one(
                        doc! {"_id":keys::id(&key)},
                        document(&key, &authority)
                            .map_err(format_error)
                            .map_err(Domain)?,
                    )
                    .upsert(true)
                    .session(session)
                    .await
                    .map_err(Driver)?;
                Ok(())
            })
        })
        .await
    }

    pub(crate) async fn next_measured_page(&self) -> Result<Vec<String>, SandboxStoreError> {
        transaction::run(self, self, |store, session| {
            Box::pin(async move {
                use TransactionEventError::{Domain, Driver};
                let key = keys::prefix("schedule", &store.config.namespace);
                let row = store
                    .collection(INVENTORY)
                    .find_one(doc! {"_id":keys::id(&key)})
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                let after = row.as_ref().and_then(|r| r.get_str("after").ok());
                let prefix = keys::prefix("stream", &store.config.namespace);
                let mut cursor = store
                    .collection(INVENTORY)
                    .find(keys::page(&prefix, after).map_err(format_error).map_err(Domain)?)
                    .sort(doc! {"_id":1})
                    .limit(16)
                    .session(&mut *session)
                    .await
                    .map_err(Driver)?;
                let mut result = Vec::new();
                while let Some(row) = cursor
                    .next(&mut *session)
                    .await
                    .transpose()
                    .map_err(Driver)?
                {
                    result.push(MeasuredStream::read(&row).map_err(format_error).map_err(Domain)?.key());
                }
                store
                    .collection(INVENTORY)
                    .replace_one(
                        doc! {"_id":keys::id(&key)},
                        doc! {"_id":keys::id(&key),"document_schema_version":1_i64,"after":result.last()},
                    )
                    .upsert(true)
                    .session(session)
                    .await
                    .map_err(Driver)?;
                Ok(result)
            })
        })
        .await
    }
}
