use super::{
    contract::{integer, outbox_binding, outbox_envelope},
    records::hash,
    EvidenceError, FrozenUsageEvent,
};
use mongodb::bson::Document;

impl FrozenUsageEvent {
    // formal: blocked — BSON and canonical JSON decode the persisted row. outbox_envelope and outbox_binding prove the envelope and custody predicates. | frozen_outbox_binds_the_canonical_payload
    pub fn read(document: &Document) -> Result<Self, EvidenceError> {
        let payload = document
            .get_binary_generic("payload")
            .map_err(|_| EvidenceError::Corrupt)?;
        if !outbox_envelope(
            payload.len(),
            document.get_i64("document_schema_version").ok() == Some(1),
            document.get_str("charge_disposition").ok() == Some("nonbillable_shadow"),
        ) {
            return Err(EvidenceError::Corrupt);
        }
        let value: serde_json::Value =
            serde_json::from_slice(payload).map_err(|_| EvidenceError::Corrupt)?;
        if serde_json_canonicalizer::to_vec(&value).map_err(|_| EvidenceError::Corrupt)? != *payload
        {
            return Err(EvidenceError::Corrupt);
        }
        let field = |key| value[key].as_str().ok_or(EvidenceError::Corrupt);
        let event_id = field("event_id")?;
        let stream_id = field("stream_id")?;
        for id in [event_id, stream_id] {
            if !uuid::Uuid::parse_str(id)
                .is_ok_and(|v| v.get_version_num() == 4 && v.to_string() == id)
            {
                return Err(EvidenceError::Corrupt);
            }
        }
        let sequence = integer(field("sequence")?).map_err(|_| EvidenceError::Corrupt)?;
        let produced_at_ms =
            integer(field("produced_at_ms")?).map_err(|_| EvidenceError::Corrupt)?;
        let digest = hash(payload);
        if !outbox_binding(
            value["schema_version"] == 1,
            sequence,
            document.get_str("_id").ok() == Some(event_id),
            document.get_str("stream_id").ok() == Some(stream_id),
            document.get_i64("sequence").ok() == i64::try_from(sequence).ok(),
            document.get_str("digest").ok() == Some(digest.as_str()),
            document.get_str("owner").ok() == value["owner_ref"]["subject"].as_str(),
            document.get_str("sandbox_id").ok() == value["sandbox_id"].as_str(),
        ) {
            return Err(EvidenceError::Corrupt);
        }
        Ok(Self {
            event_id: event_id.into(),
            stream_id: stream_id.into(),
            namespace: field("producer_namespace")?.into(),
            sequence,
            digest,
            produced_at_ms,
            payload: payload.clone(),
        })
    }
}
