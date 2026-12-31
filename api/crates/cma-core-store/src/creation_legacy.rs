//! What the rows from before the creation certificate still prove about one creation request.

use std::time::Duration;

use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, spec::BinarySubtype, Bson, Document},
    ClientSession, Database,
};
use serde::Deserialize;

use crate::creation_evidence::{
    has_no_existing_target, legacy_bootstrap_lookup, legacy_claim_lookup, legacy_claim_visible,
    legacy_creation_sandbox, legacy_origin_absence, legacy_origin_lookup, legacy_receipt_bytes,
    legacy_wire_evidence, LegacyWireEnvelope, LegacyWireEvidence, RetainedCreationOrigin,
    RetainedReceipt, MAX_LEGACY_RECEIPT_BYTES,
};
use crate::DOCUMENT_SCHEMA_VERSION as VERSION;

pub mod rules;
use rules::{
    claim_answer, created_sandbox_exact, current_row, legacy_source, lifecycle_identity,
    receipt_created, ClaimAnswer, ClaimFacts, IdentityAnswer, LegacySource, StoredClaim,
};
pub use rules::{LegacyGap, LegacyOperation, WireAlgorithm};

/// One creation request as its caller describes it.
#[derive(Clone, Copy)]
pub struct LegacyRequest<'a> {
    pub operation: LegacyOperation,
    pub algorithm: WireAlgorithm,
    pub owner: &'a str,
    pub key: &'a str,
    pub deployment: &'a str,
    pub wire_digest: &'a str,
    pub claim_id: Option<&'a str>,
    pub operation_id: Option<&'a str>,
}

/// What the old rows prove.
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyOutcome {
    Gap(LegacyGap),
    Created {
        reference: String,
        sandbox_id: String,
        operation_id: Option<String>,
    },
    InProgress {
        operation_id: Option<String>,
    },
}

/// The old rows cannot be read, or they belong to another request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyRefusal {
    Unavailable,
    Conflict,
}

/// The collections with creation rows from before the certificate.
#[derive(Clone, Copy)]
pub struct LegacyCreation {
    pub claims: &'static str,
    pub operations: &'static str,
    pub custody: bool,
    pub io_budget: Duration,
    pub work_version: fn(&Document) -> Result<(), String>,
}

// formal: no decision — Report every failed read as unavailable evidence.
fn unavailable<E>(_: E) -> LegacyRefusal {
    LegacyRefusal::Unavailable
}

// formal: core — Accept only a row of the current schema version. | creation_legacy::rules::current_row
fn require_current(row: &Document) -> Result<(), LegacyRefusal> {
    if current_row(row.get_i64("document_schema_version").ok(), VERSION) {
        Ok(())
    } else {
        Err(LegacyRefusal::Unavailable)
    }
}

impl LegacyCreation {
    // formal: core — Read the claim of a Sandbox creation or the operation of an Agent bootstrap. | creation_legacy::rules::legacy_source
    pub async fn resolve(
        &self,
        snapshot: &Database,
        request: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<LegacyOutcome, LegacyRefusal> {
        match legacy_source(request.operation, self.custody) {
            LegacySource::Claim => self.claim(snapshot, request, session).await,
            LegacySource::NotCovered => Ok(LegacyOutcome::Gap(LegacyGap::CoverageUnavailable)),
            LegacySource::Lifecycle => self.lifecycle(snapshot, request, session).await,
        }
    }

    // formal: core — Answer a Sandbox creation from its exact retained claim and receipt. | serde_json | Decode the stored response and its created Sandbox. | creation_legacy::rules::claim_answer
    async fn claim(
        &self,
        snapshot: &Database,
        request: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<LegacyOutcome, LegacyRefusal> {
        let Some(row) = self
            .read_claim(snapshot, request.owner, request.key, session)
            .await?
        else {
            return Ok(LegacyOutcome::Gap(LegacyGap::NoDurableEvidence));
        };
        let facts = ClaimFacts {
            claim: stored_claim(&row),
            fingerprint: generic_bytes(row.get("fingerprint")),
            oversize: row.get_bool("oversize").ok(),
            receipt: receipt(&row),
            live: row.get_bool("live").ok(),
        };
        let (claim, bytes) = match claim_answer(
            request.algorithm,
            request.claim_id,
            request.wire_digest,
            facts,
        ) {
            ClaimAnswer::Gap(gap) => return Ok(LegacyOutcome::Gap(gap)),
            ClaimAnswer::Unreadable => return Err(LegacyRefusal::Unavailable),
            ClaimAnswer::Conflict => return Err(LegacyRefusal::Conflict),
            ClaimAnswer::InProgress => return Ok(LegacyOutcome::InProgress { operation_id: None }),
            ClaimAnswer::Receipt(claim, bytes) => (claim, bytes),
        };
        #[derive(Deserialize)]
        struct Envelope {
            status: u16,
            body: Vec<u8>,
        }
        #[derive(Deserialize)]
        struct Created {
            id: String,
            owner: String,
        }
        let outcome: Envelope = serde_json::from_slice(bytes).map_err(unavailable)?;
        if !receipt_created(outcome.status) {
            return Ok(LegacyOutcome::Gap(LegacyGap::NoDurableEvidence));
        }
        let created: Created = serde_json::from_slice(&outcome.body).map_err(unavailable)?;
        if !created_sandbox_exact(&created.id, &created.owner, request.owner) {
            return Err(LegacyRefusal::Unavailable);
        }
        Ok(LegacyOutcome::Created {
            reference: claim.to_owned(),
            sandbox_id: created.id,
            operation_id: None,
        })
    }

    /// The stored response of an accepted Sandbox creation. The outer value is empty without a claim.
    // formal: core — Return the retained response bytes only within the decode limit. | creation_evidence::legacy_receipt_bytes
    pub async fn cached_response(
        &self,
        database: &Database,
        owner: &str,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<Option<Vec<u8>>>, LegacyRefusal> {
        let Some(row) = self.read_claim(database, owner, key, session).await? else {
            return Ok(None);
        };
        // This namespace is permanently single-generation and the exact identity
        // was already accepted by the proof store.
        let bytes = legacy_receipt_bytes(receipt(&row)).ok_or(LegacyRefusal::Unavailable)?;
        Ok(Some(bytes.map(<[u8]>::to_vec)))
    }

    // formal: core — Read the claim of exactly this owner and key, and leave out an expired one. | MongoDB | The server compares the stored times with its own clock. | creation_evidence::legacy_claim_visible
    async fn read_claim(
        &self,
        database: &Database,
        owner: &str,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, LegacyRefusal> {
        let size =
            doc! {"$cond":[{"$eq":[{"$type":"$outcome"},"binData"]},{"$binarySize":"$outcome"},0]};
        let lookup = legacy_claim_lookup(owner, key);
        let (subject_field, subject) = lookup.subject;
        let (operation_field, operation) = lookup.operation;
        let (key_field, key) = lookup.key;
        let pipeline = vec![
            doc! {"$match":{ (lookup.compound_id): { subject_field: subject, operation_field: operation, key_field: key } }},
            doc! {"$project":{
                "claim_id":1, "document_schema_version":1,"fingerprint":1,
                "outcome_type":{"$type":"$outcome"},
                "expired":{"$and":[{"$ne":[{"$ifNull":["$expires_at",Bson::Null]},Bson::Null]},{"$lte":["$expires_at","$$NOW"]}]},
                "retained":{"$and":[{"$eq":[{"$type":"$expires_at"},"date"]},{"$gt":["$expires_at","$$NOW"]}]},
                "live":{"$and":[{"$eq":[{"$type":"$lease_expires_at"},"date"]},{"$gt":["$lease_expires_at","$$NOW"]},{"$ne":["$recovery_required",true]}]},
                "oversize":{"$gt":[size.clone(),MAX_LEGACY_RECEIPT_BYTES]},
                "outcome":{"$cond":[{"$and":[{"$eq":[{"$type":"$outcome"},"binData"]},{"$lte":[size,MAX_LEGACY_RECEIPT_BYTES]},{"$eq":[{"$type":"$expires_at"},"date"]},{"$gt":["$expires_at","$$NOW"]}]},"$outcome","$$REMOVE"]},
            }},
        ];
        let mut cursor = database
            .collection::<Document>(self.claims)
            .aggregate(pipeline)
            .max_time(self.io_budget)
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let row = cursor
            .stream(session)
            .try_next()
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(None) };
        require_current(&row)?;
        let visible = legacy_claim_visible(
            row.get_bool("expired").ok(),
            row.get_str("outcome_type").ok(),
            row.get_bool("retained").ok(),
        )
        .ok_or(LegacyRefusal::Unavailable)?;
        Ok(visible.then_some(row))
    }

    // formal: core — Answer an Agent bootstrap from its exact operation and the Sandbox that it created. | creation_legacy::rules::lifecycle_identity
    async fn lifecycle(
        &self,
        snapshot: &Database,
        request: LegacyRequest<'_>,
        session: &mut ClientSession,
    ) -> Result<LegacyOutcome, LegacyRefusal> {
        let lookup = legacy_bootstrap_lookup(request.owner, request.key);
        let (owner_field, owner) = lookup.owner;
        let (key_field, key) = lookup.key;
        let row = snapshot.collection::<Document>(self.operations)
            .find_one(doc! { owner_field: owner, key_field: key })
            .projection(doc! {"status":1,"creation_wire":1,"sandbox_id":1,"document_schema_version":1,"input.request.sandbox_id":1,"input.request.workspace_id":1})
            .max_time(self.io_budget).session(&mut *session).await.map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(LegacyOutcome::Gap(LegacyGap::NoDurableEvidence));
        };
        require_current(&row)?;
        let operation_id = row.get_str("_id").map_err(unavailable)?;
        match lifecycle_identity(operation_id, request.operation_id) {
            IdentityAnswer::Exact => {}
            IdentityAnswer::Unreadable => return Err(LegacyRefusal::Unavailable),
            IdentityAnswer::Conflict => return Err(LegacyRefusal::Conflict),
        }
        let envelope = match row.get("creation_wire") {
            None => LegacyWireEnvelope::Missing,
            Some(Bson::Document(wire)) => LegacyWireEnvelope::Present(wire),
            Some(_) => LegacyWireEnvelope::Malformed,
        };
        match legacy_wire_evidence(
            envelope,
            matches!(request.algorithm, WireAlgorithm::Nyxid),
            request.deployment,
            request.wire_digest,
            |wire| (wire.get_str("deployment").ok(), wire.get_str("digest").ok()),
        ) {
            LegacyWireEvidence::Exact => {}
            LegacyWireEvidence::Unavailable => {
                return Ok(LegacyOutcome::Gap(LegacyGap::FingerprintUnavailable))
            }
            LegacyWireEvidence::Malformed => return Err(LegacyRefusal::Unavailable),
            LegacyWireEvidence::Conflict => return Err(LegacyRefusal::Conflict),
        }
        let input = row
            .get_document("input")
            .and_then(|value| value.get_document("request"))
            .map_err(unavailable)?;
        if !has_no_existing_target(
            !matches!(input.get("sandbox_id"), None | Some(Bson::Null)),
            !matches!(input.get("workspace_id"), None | Some(Bson::Null)),
        ) {
            return Ok(LegacyOutcome::Gap(LegacyGap::NoDurableEvidence));
        }
        let lookup = legacy_origin_lookup(request.owner, operation_id);
        let (owner_field, owner) = lookup.owner;
        let (kind_field, kind) = lookup.kind;
        let (operation_field, operation) = lookup.operation;
        let [id, schema, record_owner, record_origin] = lookup.projection;
        let include = lookup.include;
        let origin = snapshot.collection::<Document>("sandboxes")
            .find_one(doc! { owner_field: owner, kind_field: kind, operation_field: operation })
            .projection(doc! { id: include, schema: include, record_owner: include, record_origin: include })
            .max_time(self.io_budget).session(session).await.map_err(unavailable)?;
        if let Some(origin) = origin {
            (self.work_version)(&origin).map_err(unavailable)?;
            let id = origin.get_str("_id").map_err(unavailable)?;
            let sandbox = origin.get_document("record").map_err(unavailable)?;
            let lineage = sandbox.get_document("origin").map_err(unavailable)?;
            let sandbox_id = legacy_creation_sandbox(
                request.owner,
                operation_id,
                RetainedCreationOrigin {
                    sandbox_id: id,
                    owner: sandbox.get_str("owner").map_err(unavailable)?,
                    kind: lineage.get_str("type").map_err(unavailable)?,
                    operation: lineage.get_str("operation_id").map_err(unavailable)?,
                },
                row.get_str("sandbox_id").ok(),
            )
            .ok_or(LegacyRefusal::Unavailable)?;
            return Ok(LegacyOutcome::Created {
                reference: operation_id.to_owned(),
                sandbox_id: sandbox_id.to_owned(),
                operation_id: Some(operation_id.to_owned()),
            });
        }
        let live = legacy_origin_absence(row.get_str("sandbox_id").ok(), || {
            row.get_str("status").ok()
        })
        .ok_or(LegacyRefusal::Unavailable)?;
        Ok(if live {
            LegacyOutcome::InProgress {
                operation_id: Some(operation_id.to_owned()),
            }
        } else {
            LegacyOutcome::Gap(LegacyGap::RecoveryRequired)
        })
    }
}

// formal: blocked — Borrow the bytes of a generic binary value and of no other value. | BSON binary subtype | Decided by creation_legacy::rules::claim_answer from this view. | creation_legacy::stored_values_are_read_only_in_their_own_type
#[doc(hidden)]
pub fn generic_bytes(value: Option<&Bson>) -> Option<&[u8]> {
    match value {
        Some(Bson::Binary(binary)) if binary.subtype == BinarySubtype::Generic => {
            Some(&binary.bytes)
        }
        _ => None,
    }
}

// formal: blocked — Tell a missing response from generic bytes and from any other value. | BSON Document | Decided by creation_legacy::rules::claim_answer and creation_evidence::legacy_receipt_bytes from this view. | creation_legacy::stored_values_are_read_only_in_their_own_type
#[doc(hidden)]
pub fn receipt(row: &Document) -> RetainedReceipt<'_> {
    match (row.get("outcome"), generic_bytes(row.get("outcome"))) {
        (None | Some(Bson::Null), _) => RetainedReceipt::Absent,
        (_, Some(bytes)) => RetainedReceipt::Generic(bytes),
        (_, None) => RetainedReceipt::Invalid,
    }
}

// formal: blocked — Tell a missing claim ID from text and from any other value. | BSON Document | Decided by creation_legacy::rules::claim_answer from this view. | creation_legacy::stored_values_are_read_only_in_their_own_type
#[doc(hidden)]
pub fn stored_claim(row: &Document) -> StoredClaim<'_> {
    match row.get("claim_id") {
        None | Some(Bson::Null) => StoredClaim::Absent,
        Some(Bson::String(id)) => StoredClaim::Text(id),
        Some(_) => StoredClaim::Other,
    }
}
