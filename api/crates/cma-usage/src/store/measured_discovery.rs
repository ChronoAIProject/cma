use crate::measured_discovery_plan::{
    discovery_action, discovery_authority_matches, discovery_issuer_matches, discovery_minute,
    discovery_resume, measured_schedule_cursor, DiscoveryAction, DiscoveryWrite, DISCOVERY_PAGE_SIZE,
};
use crate::measured_delivery_storage::delivery_document;
use crate::measured_record_rules::current_measured_schema;
use crate::store::{
    measured_export_keys::{self as keys, KeyError},
    measured_export_records::{document, Authority, MeasuredRecordError, MeasuredStream},
};
use mongodb::{bson::{doc, Document}, ClientSession, Collection};

pub struct DiscoverySource {
    pub id: String,
    pub source_epoch: String,
    pub namespace: String,
    pub owner: String,
    pub owner_issuer: String,
    pub sandbox_id: String,
    pub capture_start: u64,
    pub tracking_started_at: u64,
}

pub struct DiscoveryRequest<'a> {
    pub namespace: &'a str,
    pub owner_issuer: &'a str,
    pub now: u64,
}

pub trait DiscoverySources {
    type Error;

    fn decode_authority(&self, row: &Document) -> Result<Authority, Self::Error>;
    fn decode_source(&self, row: &Document) -> Result<DiscoverySource, Self::Error>;
    fn measured_stream_id(&self, source: &DiscoverySource) -> String;
}

pub enum DiscoveryError<E> {
    Driver(mongodb::error::Error),
    Source(E),
    Record(MeasuredRecordError),
    Key(KeyError),
    Corrupt,
}

// formal: core — The caller owns the MongoDB transaction, codecs and ID formatter.
// Apply the exact retained authority, start-minute and resume rules before each write.
// | measured_discovery_plan::discovery_authority_matches | measured_discovery_plan::discovery_issuer_matches | measured_discovery_plan::discovery_minute | measured_discovery_plan::discovery_action | measured_discovery_plan::discovery_resume
pub async fn discover_measured<S: DiscoverySources>(
    inventory: &Collection<Document>,
    streams: &Collection<Document>,
    request: DiscoveryRequest<'_>,
    source: &S,
    session: &mut ClientSession,
) -> Result<(), DiscoveryError<S::Error>> {
    let authority_key = keys::prefix("authority", request.namespace);
    let saved = inventory
        .find_one(doc! {"_id":keys::id(&authority_key)})
        .session(&mut *session)
        .await
        .map_err(DiscoveryError::Driver)?;
    let mut authority = match saved.as_ref() {
        Some(row) => source.decode_authority(row).map_err(DiscoveryError::Source)?,
        None => Authority {
            namespace: request.namespace.to_owned(),
            owner_issuer: request.owner_issuer.to_owned(),
            capture_start: discovery_minute(request.now).ok_or(DiscoveryError::Corrupt)?,
            after: None,
        },
    };
    if !discovery_authority_matches(
        &authority.namespace,
        &authority.owner_issuer,
        request.namespace,
        request.owner_issuer,
        authority.capture_start,
    ) {
        return Err(DiscoveryError::Corrupt);
    }
    let mut filter = doc! {"namespace":&authority.namespace};
    if let Some(after) = &authority.after {
        filter.insert("_id", doc! {"$gt":after});
    }
    let mut cursor = streams
        .find(filter)
        .sort(doc! {"_id":1})
        .limit(DISCOVERY_PAGE_SIZE as i64)
        .session(&mut *session)
        .await
        .map_err(DiscoveryError::Driver)?;
    let mut count = 0;
    while let Some(row) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(DiscoveryError::Driver)?
    {
        let retained = source.decode_source(&row).map_err(DiscoveryError::Source)?;
        if !discovery_issuer_matches(&authority.owner_issuer, &retained.owner_issuer) {
            return Err(DiscoveryError::Corrupt);
        }
        let stream_key = keys::stream(&authority.namespace, &retained.id);
        let existing = inventory
            .find_one(doc! {"_id":keys::id(&stream_key)})
            .session(&mut *session)
            .await
            .map_err(DiscoveryError::Driver)?;
        let action = discovery_action(existing.is_some(), authority.capture_start, retained.capture_start)
            .ok_or(DiscoveryError::Corrupt)?;
        if let DiscoveryAction::Create { minute, writes } = action {
            let measured = MeasuredStream {
                id: source.measured_stream_id(&retained),
                source_stream: retained.id.clone(),
                source_epoch: retained.source_epoch,
                namespace: retained.namespace,
                owner: retained.owner,
                owner_issuer: retained.owner_issuer,
                sandbox_id: retained.sandbox_id,
                capture_start: minute,
                tracking_started_at: retained.tracking_started_at,
                next_minute: minute,
                replay_minute: minute,
                sequence: 0,
                previous_digest: None,
                replay_turn: false,
            };
            for write in writes {
                let record = match write {
                    DiscoveryWrite::Stream => measured.document().map_err(DiscoveryError::Record)?,
                    DiscoveryWrite::DeliveryIndex => {
                        delivery_document(&measured.namespace, &measured.id, &measured.source_stream)
                    },
                };
                inventory.insert_one(record).session(&mut *session).await.map_err(DiscoveryError::Driver)?;
            }
        }
        authority.after = Some(retained.id);
        count += 1;
    }
    authority.after = discovery_resume(count, authority.after);
    let encoded = document(&authority_key, &authority).map_err(DiscoveryError::Record)?;
    inventory
        .replace_one(doc! {"_id":keys::id(&authority_key)}, encoded)
        .upsert(true)
        .session(session)
        .await
        .map_err(DiscoveryError::Driver)?;
    Ok(())
}

// formal: core — Apply the verified typed index range and retain the exact last returned key. | usage_export_key_rules::measured_page_start | measured_discovery_plan::measured_schedule_cursor
pub async fn next_measured_page<E>(
    inventory: &Collection<Document>,
    namespace: &str,
    session: &mut ClientSession,
) -> Result<Vec<String>, DiscoveryError<E>> {
    let schedule_key = keys::prefix("schedule", namespace);
    let row = inventory
        .find_one(doc! {"_id":keys::id(&schedule_key)})
        .session(&mut *session)
        .await
        .map_err(DiscoveryError::Driver)?;
    let after = row.as_ref().and_then(|row| row.get_str("after").ok());
    let prefix = keys::prefix("stream", namespace);
    let page = keys::page(&prefix, after).map_err(DiscoveryError::Key)?;
    let mut cursor = inventory
        .find(page)
        .sort(doc! {"_id":1})
        .limit(16)
        .session(&mut *session)
        .await
        .map_err(DiscoveryError::Driver)?;
    let mut result = Vec::new();
    while let Some(row) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(DiscoveryError::Driver)?
    {
        result.push(MeasuredStream::read(&row).map_err(DiscoveryError::Record)?.key());
    }
    inventory
        .replace_one(
            doc! {"_id":keys::id(&schedule_key)},
            doc! {"_id":keys::id(&schedule_key),"document_schema_version":current_measured_schema(),
                "after":measured_schedule_cursor(&result)},
        )
        .upsert(true)
        .session(session)
        .await
        .map_err(DiscoveryError::Driver)?;
    Ok(result)
}

#[cfg(test)]
#[path = "measured_discovery_tests.rs"]
mod tests;
