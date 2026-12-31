use super::*;

pub(super) fn event_document(
    event: &ErasureEvent,
    expiry: Option<&str>,
) -> Result<Document, AccountDeletionError> {
    cma_account::receipts::event_document(
        event,
        expiry,
        super::super::schema::DOCUMENT_SCHEMA_VERSION,
    )
}

#[cfg(test)]
impl MongoAccountDeletionStore {
    pub(super) async fn events(
        &self,
        id: &AccountDeletionId,
    ) -> Result<Vec<ErasureEvent>, AccountDeletionError> {
        let mut cursor = self
            .events
            .find(doc! {"deletion_id":id.as_str()})
            .sort(doc! {"seq":1})
            .await
            .map_err(driver)?;
        let mut events = Vec::new();
        while let Some(mut row) = cursor.try_next().await.map_err(driver)? {
            row.remove("_id");
            row.remove("document_schema_version");
            row.remove("expire_at");
            events.push(mongodb::bson::deserialize_from_document(row).map_err(|_| {
                AccountDeletionError::Store("malformed account deletion event".into())
            })?);
        }
        Ok(events)
    }
}
