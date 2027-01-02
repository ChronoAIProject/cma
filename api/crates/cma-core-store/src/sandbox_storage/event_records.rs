//! BSON records for the Sandbox event stream.

use super::event_rules::{
    marker_of, renewal_notice, sandbox_event_identity_matches, stored_renewal, CredentialEvent,
    MarkerCell, RenewalMarker, StoredRenewal,
};
use super::records::{read_record, record_bson, signed};
use crate::DOCUMENT_SCHEMA_VERSION;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Bson, Document};

const RENEWAL_MARKER: &str = "credential_renewal_requires_approval";

/// Name what an event says about its credential, without deciding how it is stored.
// formal: blocked — Name the credential fact of an event and copy its key generation. | Sandbox event type | renewal_notice and stored_renewal decide from this name. | sandbox_event_storage::every_event_kind_keeps_its_own_credential_name
pub fn credential_event(kind: &SandboxEventKind) -> CredentialEvent {
    match kind {
        SandboxEventKind::CredentialChanged { key_generation } => {
            CredentialEvent::Changed(*key_generation)
        }
        SandboxEventKind::CredentialRenewalApprovalRequired { key_generation } => {
            CredentialEvent::RenewalApprovalRequired(*key_generation)
        }
        _ => CredentialEvent::Other,
    }
}

/// Name the stored renewal marker, without deciding whether the event may carry it.
// formal: core — Name the BSON type of the marker, with its Boolean value. | BSON Document | Every value is passed as stored and the answer is returned unchanged. | sandbox_storage::event_rules::marker_of
pub fn renewal_marker(document: &Document) -> RenewalMarker {
    marker_of(match document.get(RENEWAL_MARKER) {
        None => MarkerCell::Missing,
        Some(Bson::Boolean(set)) => MarkerCell::Boolean(*set),
        Some(_) => MarkerCell::Other,
    })
}

// formal: blocked — Format the Sandbox ID and zero-padded sequence as the existing Mongo key. | String formatting | No choice here. Both values are written as given. | sandbox_event_storage::sandbox_event_bson_requires_exact_identity_and_signed_sequence
pub fn event_id(id: &SandboxId, seq: u64) -> String {
    format!("{}:{seq:020}", id.as_str())
}

// formal: core — Encode the original Sandbox ID, a representable sequence and the event, with a renewal notice in its older form beside its marker. | BSON and Serde encoders | Also decided by cma_kit_mongo::integer::signed_value. | sandbox_storage::event_rules::renewal_notice
pub fn event_document(event: &SandboxEvent) -> Result<Document, SandboxStoreError> {
    // Older readers can still replay a credential-change event at this sequence.
    // The outer projection carries the more precise meaning for current readers.
    let mut stored = event.clone();
    let notice = renewal_notice(credential_event(&event.kind));
    if let Some(key_generation) = notice {
        stored.kind = SandboxEventKind::CredentialChanged { key_generation };
    }
    let mut document = doc! {
        "_id": event_id(&event.sandbox_id, event.seq),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "sandbox_id": event.sandbox_id.as_str(),
        "seq": signed(event.seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)?,
        "record": record_bson(&stored).map_err(SandboxStoreError::Corrupt)?,
    };
    if notice.is_some() {
        document.insert(RENEWAL_MARKER, true);
    }
    Ok(document)
}

// formal: core — Require the stored identity and sequence to match the decoded event. | BSON Document | Pass the same three stored fields and their independently decoded values. The renewal marker is also decided by sandbox_storage::event_rules::stored_renewal. | sandbox_storage::event_rules::sandbox_event_identity_matches
pub fn read_event(document: &Document) -> Result<SandboxEvent, SandboxStoreError> {
    let mut event: SandboxEvent = read_record(document).map_err(SandboxStoreError::Corrupt)?;
    let seq = signed(event.seq, "sandbox event sequence").map_err(SandboxStoreError::Corrupt)?;
    if !sandbox_event_identity_matches(
        (
            document.get_str("_id").ok(),
            document.get_str("sandbox_id").ok(),
            document.get_i64("seq").ok(),
        ),
        (
            &event_id(&event.sandbox_id, event.seq),
            event.sandbox_id.as_str(),
            seq,
        ),
    ) {
        return Err(SandboxStoreError::Corrupt(
            "sandbox event query fields disagree with its record".into(),
        ));
    }
    match stored_renewal(renewal_marker(document), credential_event(&event.kind)) {
        StoredRenewal::Original => {}
        StoredRenewal::ApprovalRequired(key_generation) => {
            event.kind = SandboxEventKind::CredentialRenewalApprovalRequired { key_generation };
        }
        StoredRenewal::WrongEvent => {
            return Err(SandboxStoreError::Corrupt(
                "invalid credential renewal event".into(),
            ));
        }
        StoredRenewal::WrongMarker => {
            return Err(SandboxStoreError::Corrupt(
                "invalid credential renewal marker".into(),
            ));
        }
    }
    Ok(event)
}
