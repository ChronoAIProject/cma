//! Persistent authority for a single content-addressed source key.
use crate::document_artifacts::{DocumentError, DocumentSourceReservation};
use mongodb::bson::{doc, DateTime, Document};

use crate::rules::mongo_authority::{
    authority_condition, authority_key, authority_lease, decoded_field, legacy_condition, AuthorityKey,
};
pub(super) use crate::rules::mongo_authority::AUTHORITY_VERSION;

pub(super) use crate::rules::SourceState as State;

pub(super) use crate::rules::{Authority, Lease};

impl Authority {
    // formal: blocked — reservation_id draws a UUID and BSON DateTime::timestamp_millis supplies the sampled time. initial_authority fixes the exact initial record.
    pub(super) fn initial(
        source: &DocumentSourceReservation,
        published: bool,
        now: DateTime,
    ) -> Self {
        crate::rules::initial_authority(
            source.clone(),
            published,
            reservation_id(),
            now.timestamp_millis(),
        )
    }

    // formal: blocked — BSON Document getters supply source, version, fence and lease values. state_from_tag and authority_fields check the actual tag, key, versions, reservation, state and lease on decoded fields.
    pub(super) fn decode(row: &Document) -> Result<Self, DocumentError> {
        let source = DocumentSourceReservation {
            owner_hash: string(row, "owner_hash")?.to_owned(),
            document_id: string(row, "document_id")?.to_owned(),
            sha256: string(row, "sha256")?.to_owned(),
            bytes: super::quota::number(row, "bytes")?,
        };
        let state = crate::rules::state_from_tag(string(row, "state")?)?;
        let generation = super::quota::number(row, "generation")?;
        let fence = super::quota::number(row, "fence")?;
        let reservation = string(row, "reservation")?.to_owned();
        let delete_generation = row
            .contains_key("delete_generation")
            .then(|| super::quota::number(row, "delete_generation"))
            .transpose()?;
        let updated_at = *row
            .get_datetime("updated_at")
            .map_err(|_| DocumentError::Corrupt)?;
        let holder = decoded_field(row.contains_key("claim_holder"), row.get_str("claim_holder").ok());
        let until = decoded_field(
            row.contains_key("claim_until"),
            row.get_datetime("claim_until").ok().map(|time| time.timestamp_millis()),
        );
        let lease = authority_lease(holder, until)?.map(|lease| Lease {
            holder: lease.holder.to_owned(),
            until: lease.until,
        });
        let authority = Self {
            source,
            state,
            generation,
            reservation,
            fence,
            delete_generation,
            updated_at: updated_at.timestamp_millis(),
            lease,
        };
        crate::rules::authority_fields(
            &authority,
            row.get_i64("document_schema_version").ok(),
            row.get_i64("authority_version").ok(),
            string(row, "_id")?,
            &key(&authority.source),
            string(row, "kind")?,
        )?;
        Ok(authority)
    }

    // formal: blocked — The BSON doc macro renders the exact custody and identity fields from authority_condition.
    pub(super) fn condition(&self) -> Document {
        let plan = authority_condition(self);
        doc! {
            "_id": render_key(plan.key),
            "document_schema_version": plan.schema, "authority_version": plan.version,
            "state": plan.state, "generation": plan.generation,
            "reservation": plan.reservation, "fence": plan.fence,
        }
    }

    // formal: blocked — The BSON doc macro and DateTime::from_millis encode authority timestamps and optional lease fields. state_tag supplies the exact durable tag.
    pub(super) fn encoded(&self) -> Document {
        let mut row = doc! {
            "_id": key(&self.source),
            "document_schema_version": 1_i64, "authority_version": AUTHORITY_VERSION,
            "kind": "source_commit",
            "owner_hash": &self.source.owner_hash, "document_id": &self.source.document_id,
            "sha256": &self.source.sha256, "bytes": self.source.bytes as i64,
            "state": crate::rules::state_tag(self.state), "generation": self.generation as i64,
            "reservation": &self.reservation, "fence": self.fence as i64,
            "updated_at": DateTime::from_millis(self.updated_at),
        };
        if let Some(generation) = self.delete_generation {
            row.insert("delete_generation", generation as i64);
        }
        if let Some(lease) = &self.lease {
            row.insert("claim_holder", &lease.holder);
            row.insert("claim_until", DateTime::from_millis(lease.until));
        }
        row
    }

    // formal: core — Supply the sampled clock. | rules::renew_authority
    pub(super) fn renew(&mut self, now: DateTime) -> Result<(), DocumentError> {
        crate::rules::renew_authority(self, now.timestamp_millis(), None)
    }

    // formal: core — Supply the requested reservation and sampled clock. | rules::renew_authority
    pub(super) fn publish(
        &mut self,
        generation: u64,
        reservation: &str,
        now: DateTime,
    ) -> Result<(), DocumentError> {
        crate::rules::renew_authority(
            self,
            now.timestamp_millis(),
            Some((generation, reservation)),
        )
    }

    #[cfg(test)]
    // formal: core — Supply the new lease and sampled clock. | rules::claim_authority
    pub(super) fn claim_delete(
        &mut self,
        lease: Lease,
        now: DateTime,
    ) -> Result<u64, DocumentError> {
        crate::rules::claim_authority(self, lease, now.timestamp_millis())
    }

    // formal: core — Supply the delete generation and claimant. | rules::settle_authority
    pub(super) fn settle(&mut self, generation: u64, holder: &str) -> Result<(), DocumentError> {
        crate::rules::settle_authority(self, generation, holder)
    }

    // formal: core — Supply a fresh reservation and sampled clock. | rules::recreate_authority
    pub(super) fn recreate(&mut self, now: DateTime) -> Result<(), DocumentError> {
        crate::rules::recreate_authority(self, now.timestamp_millis(), reservation_id)
    }
}

// formal: no decision — Generate a fresh UUID and hash its bytes for the reservation identity.
pub(super) fn reservation_id() -> String {
    crate::document_artifacts::digest(uuid::Uuid::new_v4().as_bytes())
}

// formal: core — Apply the required-value rule to the actual typed BSON lookup. | rules::required_stored_value
fn string<'a>(row: &'a Document, field: &str) -> Result<&'a str, DocumentError> {
    crate::rules::required_stored_value(row.get_str(field).ok())
}

// formal: no decision — Format the ledger key for this source.
pub(super) fn key(source: &DocumentSourceReservation) -> String {
    render_key(authority_key(source))
}

// formal: no decision — Format the four key parts exactly as supplied.
fn render_key(key: AuthorityKey<'_>) -> String {
    format!("{}:{}:{}:{}", key.prefix, key.owner, key.document, key.sha256)
}

// formal: blocked — The BSON doc macro renders the exact legacy_condition.
pub(super) fn legacy_filter(source: &DocumentSourceReservation) -> Document {
    let plan = legacy_condition(source);
    doc! { "_id": render_key(plan.key), "document_schema_version": plan.schema,
        "authority_version": { "$exists": plan.version_exists } }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document_artifacts::digest;

    #[test]
    fn required_authority_string_refuses_missing_or_malformed_fields() {
        let record = doc! {"owner_hash": "owner-a", "document_id": 17_i32};
        assert_eq!(string(&record, "owner_hash"), Ok("owner-a"));
        assert_eq!(string(&record, "document_id"), Err(DocumentError::Corrupt));
        assert_eq!(string(&record, "sha256"), Err(DocumentError::Corrupt));
    }

    #[test]
    fn a_lost_delete_keeps_its_generation_through_takeover_and_recreation() {
        let source = DocumentSourceReservation {
            owner_hash: digest(b"owner"),
            document_id: "doc_00000000000000000000000000000001".into(),
            sha256: digest(b"body"),
            bytes: 4,
        };
        let at = DateTime::from_millis;
        let mut authority = Authority::initial(&source, true, at(1));
        let original_upload = authority.reservation.clone();
        let first = Lease {
            holder: digest(b"first"),
            until: 5,
        };
        let second = Lease {
            holder: digest(b"second"),
            until: 9,
        };
        let deleting = authority.claim_delete(first.clone(), at(2)).unwrap();
        let mut authority = Authority::decode(&authority.encoded()).unwrap();
        assert_eq!(authority.renew(at(3)), Err(DocumentError::Unavailable));
        assert_eq!(
            authority.publish(1, &original_upload, at(3)),
            Err(DocumentError::Conflict)
        );
        assert_eq!(
            authority.claim_delete(second.clone(), at(4)),
            Err(DocumentError::Conflict)
        );
        assert_eq!(authority.claim_delete(second.clone(), at(5)), Ok(deleting));
        assert_eq!(
            authority.settle(deleting, &first.holder),
            Err(DocumentError::Conflict)
        );
        authority.settle(deleting, &second.holder).unwrap();

        let mut authority = Authority::decode(&authority.encoded()).unwrap();
        authority.recreate(at(6)).unwrap();
        assert!(authority.generation > deleting);
        assert_ne!(authority.reservation, original_upload);
        let before = authority.clone();
        assert_eq!(
            authority.settle(deleting, &second.holder),
            Err(DocumentError::Conflict)
        );
        assert_eq!(authority, before);
        let reservation = authority.reservation.clone();
        authority
            .publish(authority.generation, &reservation, at(7))
            .unwrap();
        assert_eq!(authority.state, State::Published);
    }
}
