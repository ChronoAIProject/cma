use crate::{
    measured_record_rules::measured_id,
    usage_outbox_rules::{
        outbox_bytes_match, outbox_decimal, outbox_envelope, outbox_identity, OutboxIdentity,
        StoredOutboxIdentity,
    },
};
use cma_types::SubjectId;
use mongodb::bson::Document;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub struct FrozenUsageEvent {
    pub event_id: String,
    pub stream_id: String,
    pub namespace: String,
    pub sequence: u64,
    pub digest: String,
    pub produced_at_ms: u64,
    pub payload: Vec<u8>,
    pub receipt_payer: Option<(String, SubjectId)>,
}

#[derive(Clone, Copy, Debug)]
pub struct InvalidOutboxRecord;

impl FrozenUsageEvent {
    // formal: core — Project the BSON fields and JSON serializer output into outbox_envelope, outbox_bytes_match, measured_id, outbox_decimal, and outbox_identity. SHA-256 supplies the digest used by outbox_identity. | usage_outbox_rules::outbox_identity
    pub fn read(document: &Document) -> Result<Self, InvalidOutboxRecord> {
        let payload = document
            .get_binary_generic("payload")
            .map_err(|_| InvalidOutboxRecord)?;
        if !outbox_envelope(
            payload.len(),
            document.get_i64("document_schema_version").ok(),
            document.get_str("charge_disposition").ok(),
        ) {
            return Err(InvalidOutboxRecord);
        }
        let value: serde_json::Value =
            serde_json::from_slice(payload).map_err(|_| InvalidOutboxRecord)?;
        let canonical =
            serde_json_canonicalizer::to_vec(&value).map_err(|_| InvalidOutboxRecord)?;
        if !outbox_bytes_match(payload, &canonical) {
            return Err(InvalidOutboxRecord);
        }
        let field = |key| value[key].as_str().ok_or(InvalidOutboxRecord);
        let event_id = field("event_id")?;
        let stream_id = field("stream_id")?;
        for id in [event_id, stream_id] {
            if !measured_id(id) {
                return Err(InvalidOutboxRecord);
            }
        }
        let sequence = outbox_decimal(field("sequence")?).ok_or(InvalidOutboxRecord)?;
        let produced_at_ms = outbox_decimal(field("produced_at_ms")?).ok_or(InvalidOutboxRecord)?;
        let digest = format!("{:x}", Sha256::digest(payload));
        let payload_identity = OutboxIdentity {
            schema_version: value["schema_version"].as_i64(),
            event_id,
            stream_id,
            namespace: value["producer_namespace"].as_str(),
            sequence,
            owner: value["owner_ref"]["subject"].as_str(),
            sandbox_id: value["sandbox_id"].as_str(),
        };
        let stored_identity = StoredOutboxIdentity {
            event_id: document.get_str("_id").ok(),
            stream_id: document.get_str("stream_id").ok(),
            sequence: document.get_i64("sequence").ok(),
            digest: document.get_str("digest").ok(),
            owner: document.get_str("owner").ok(),
            sandbox_id: document.get_str("sandbox_id").ok(),
        };
        if !outbox_identity(&payload_identity, &stored_identity, &digest) {
            return Err(InvalidOutboxRecord);
        }
        let owner = &value["owner_ref"];
        let receipt_payer = owner["issuer"]
            .as_str()
            .zip(owner["subject"].as_str())
            .map(|(issuer, subject)| (issuer.to_owned(), SubjectId::new(subject)));
        Ok(Self {
            event_id: event_id.into(),
            stream_id: stream_id.into(),
            namespace: payload_identity
                .namespace
                .ok_or(InvalidOutboxRecord)?
                .into(),
            sequence,
            digest,
            produced_at_ms,
            payload: payload.clone(),
            receipt_payer,
        })
    }
}
